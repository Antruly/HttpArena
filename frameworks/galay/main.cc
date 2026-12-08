#include <galay/cpp/galay-http/server/http_server.h>
#include <galay/cpp/galay-kernel/common/sleep.hpp>

#include <brotli/encode.h>
#include <nlohmann/json.hpp>
#include <zlib.h>

#include <algorithm>
#include <cctype>
#include <charconv>
#include <chrono>
#include <csignal>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <memory>
#include <optional>
#include <pthread.h>
#include <string>
#include <string_view>
#include <system_error>
#include <vector>

namespace {

using galay::http::Http1_1ResponseBuilder;
using galay::http::HttpMethod;
using galay::http::HttpRequest;
using galay::http::HttpResponseResult;
using galay::kernel::Task;

struct Rating {
    std::int64_t score = 0;
    std::int64_t count = 0;
};

struct DatasetItem {
    std::int64_t id = 0;
    std::string name;
    std::string category;
    std::int64_t price = 0;
    std::int64_t quantity = 0;
    bool active = false;
    std::vector<std::string> tags;
    Rating rating;
};

std::vector<DatasetItem> g_dataset;

template <typename Int>
std::optional<Int> parse_int(std::string_view value)
{
    if (value.empty()) return std::nullopt;
    Int number{};
    const auto* end = value.data() + value.size();
    const auto parsed = std::from_chars(value.data(), end, number);
    if (parsed.ec != std::errc{} || parsed.ptr != end) return std::nullopt;
    return number;
}

bool load_dataset(const std::string& path)
{
    if (!std::filesystem::exists(path)) {
        return true; // Non-JSON profiles do not mount /data/dataset.json
    }
    std::ifstream file(path);
    if (!file.is_open()) {
        std::cerr << "failed to open dataset: " << path << '\n';
        return false;
    }

    auto parsed = nlohmann::json::parse(file, nullptr, false);
    if (parsed.is_discarded() || !parsed.is_array()) {
        std::cerr << "invalid dataset JSON: " << path << '\n';
        return false;
    }

    g_dataset.clear();
    g_dataset.reserve(parsed.size());
    for (const auto& entry : parsed) {
        DatasetItem item;
        item.id = entry.value("id", std::int64_t{0});
        item.name = entry.value("name", std::string{});
        item.category = entry.value("category", std::string{});
        item.price = entry.value("price", std::int64_t{0});
        item.quantity = entry.value("quantity", std::int64_t{0});
        item.active = entry.value("active", false);
        if (entry.contains("tags") && entry["tags"].is_array()) {
            for (const auto& tag : entry["tags"]) {
                if (tag.is_string()) {
                    item.tags.push_back(tag.get<std::string>());
                }
            }
        }
        if (entry.contains("rating") && entry["rating"].is_object()) {
            item.rating.score = entry["rating"].value("score", std::int64_t{0});
            item.rating.count = entry["rating"].value("count", std::int64_t{0});
        }
        g_dataset.push_back(std::move(item));
    }
    return true;
}

bool accepts_encoding(std::string_view header, std::string_view token)
{
    size_t pos = 0;
    while (pos < header.size()) {
        const size_t comma = header.find(',', pos);
        std::string_view part = comma == std::string_view::npos
            ? header.substr(pos)
            : header.substr(pos, comma - pos);
        const size_t semi = part.find(';');
        if (semi != std::string_view::npos) {
            part = part.substr(0, semi);
        }
        while (!part.empty() && std::isspace(static_cast<unsigned char>(part.front()))) {
            part.remove_prefix(1);
        }
        while (!part.empty() && std::isspace(static_cast<unsigned char>(part.back()))) {
            part.remove_suffix(1);
        }
        if (part.size() == token.size()) {
            bool match = true;
            for (size_t i = 0; i < token.size(); ++i) {
                if (std::tolower(static_cast<unsigned char>(part[i])) !=
                    std::tolower(static_cast<unsigned char>(token[i]))) {
                    match = false;
                    break;
                }
            }
            if (match) return true;
        }
        if (comma == std::string_view::npos) break;
        pos = comma + 1;
    }
    return false;
}

std::optional<std::string> compress_brotli(std::string_view input)
{
    size_t max_size = BrotliEncoderMaxCompressedSize(input.size());
    if (max_size == 0) max_size = 64;
    std::string out(max_size, '\0');
    size_t encoded_size = out.size();
    const BROTLI_BOOL ok = BrotliEncoderCompress(
        5,
        BROTLI_DEFAULT_WINDOW,
        BROTLI_MODE_TEXT,
        input.size(),
        reinterpret_cast<const uint8_t*>(input.data()),
        &encoded_size,
        reinterpret_cast<uint8_t*>(out.data()));
    if (!ok) return std::nullopt;
    out.resize(encoded_size);
    return out;
}

std::optional<std::string> compress_gzip(std::string_view input)
{
    z_stream zs{};
    if (deflateInit2(&zs, 6, Z_DEFLATED, 15 + 16, 8, Z_DEFAULT_STRATEGY) != Z_OK) {
        return std::nullopt;
    }
    const uLong bound = deflateBound(&zs, static_cast<uLong>(input.size()));
    std::string out(bound + 32, '\0');
    zs.next_in = reinterpret_cast<Bytef*>(const_cast<char*>(input.data()));
    zs.avail_in = static_cast<uInt>(input.size());
    zs.next_out = reinterpret_cast<Bytef*>(out.data());
    zs.avail_out = static_cast<uInt>(out.size());

    const int rc = deflate(&zs, Z_FINISH);
    const size_t total = zs.total_out;
    deflateEnd(&zs);
    if (rc != Z_STREAM_END) return std::nullopt;
    out.resize(total);
    return out;
}

Task<HttpResponseResult> baseline(HttpRequest request)
{
    const auto& query = request.header().args();
    const auto first = parse_int<std::int32_t>(query.get("a"));
    const auto second = parse_int<std::int32_t>(query.get("b"));
    const auto body = request.header().method() == HttpMethod::POST
        ? parse_int<std::int32_t>(request.body_str())
        : std::optional<std::int32_t>{0};

    if (!first || !second || !body) {
        co_return Http1_1ResponseBuilder::bad_request()
            .content_type("text/plain")
            .body("Invalid integer operand")
            .build_move();
    }

    const auto sum = static_cast<std::int64_t>(*first) + *second + *body;
    co_return Http1_1ResponseBuilder::ok()
        .content_type("text/plain")
        .body(std::to_string(sum))
        .build_move();
}

Task<HttpResponseResult> delay_handler(HttpRequest request)
{
    const auto ms = parse_int<std::int64_t>(request.route_params().get("ms"));
    if (!ms || *ms < 0) {
        co_return Http1_1ResponseBuilder::bad_request()
            .content_type("text/plain")
            .body("Invalid delay")
            .build_move();
    }

    if (*ms > 0) {
        co_await galay::kernel::sleep(std::chrono::milliseconds(*ms));
    }

    co_return Http1_1ResponseBuilder::ok()
        .content_type("text/plain")
        .body(std::to_string(*ms))
        .build_move();
}

Task<HttpResponseResult> json_handler(HttpRequest request)
{
    const auto parsed_count = parse_int<std::int64_t>(request.route_params().get("count"));
    const size_t n = (parsed_count && *parsed_count > 0)
        ? std::min(static_cast<size_t>(*parsed_count), g_dataset.size())
        : 0;
    const auto parsed_m = parse_int<std::int64_t>(request.header().args().get("m"));
    const std::int64_t m = parsed_m.value_or(1);

    nlohmann::json items = nlohmann::json::array();
    for (size_t i = 0; i < n; ++i) {
        const auto& item = g_dataset[i];
        items.push_back({
            {"id", item.id},
            {"name", item.name},
            {"category", item.category},
            {"price", item.price},
            {"quantity", item.quantity},
            {"active", item.active},
            {"tags", item.tags},
            {"rating", {{"score", item.rating.score}, {"count", item.rating.count}}},
            {"total", item.price * item.quantity * m},
        });
    }

    nlohmann::json payload = {
        {"items", std::move(items)},
        {"count", n},
    };
    std::string body = payload.dump();

    auto builder = Http1_1ResponseBuilder::ok();
    builder.content_type("application/json");
    const std::string ae = request.header().header_pairs().get_value("Accept-Encoding");
    if (!ae.empty()) {
        if (accepts_encoding(ae, "br")) {
            if (auto compressed = compress_brotli(body)) {
                builder.header("Content-Encoding", "br").body(std::move(*compressed));
                co_return builder.build_move();
            }
        } else if (accepts_encoding(ae, "gzip")) {
            if (auto compressed = compress_gzip(body)) {
                builder.header("Content-Encoding", "gzip").body(std::move(*compressed));
                co_return builder.build_move();
            }
        }
    }

    builder.body(std::move(body));
    co_return builder.build_move();
}

Task<HttpResponseResult> echo_handler(HttpRequest request)
{
    std::string body = request.get_body_str();
    co_return Http1_1ResponseBuilder::ok()
        .content_type("application/octet-stream")
        .body(std::move(body))
        .build_move();
}

} // namespace

int main()
{
    sigset_t signals;
    if (sigemptyset(&signals) != 0 || sigaddset(&signals, SIGINT) != 0 || sigaddset(&signals, SIGTERM) != 0) {
        std::perror("signal set");
        return EXIT_FAILURE;
    }
    if (const int error = pthread_sigmask(SIG_BLOCK, &signals, nullptr); error != 0) {
        std::cerr << "pthread_sigmask: " << std::system_category().message(error) << '\n';
        return EXIT_FAILURE;
    }

    if (!load_dataset("/data/dataset.json")) {
        return EXIT_FAILURE;
    }

    // HTTP/1.1 listener on 0.0.0.0:8080
    galay::http::HttpServerBuilder<> http_builder;
    http_builder.host("0.0.0.0").port(8080).backlog(65535);
    if (const auto r = http_builder.add_request_handler<HttpMethod::GET, HttpMethod::POST>("/baseline11", baseline); !r) {
        std::cerr << r.error().message << '\n';
        return EXIT_FAILURE;
    }
    if (const auto r = http_builder.add_request_handler<HttpMethod::GET>("/delay/:ms", delay_handler); !r) {
        std::cerr << r.error().message << '\n';
        return EXIT_FAILURE;
    }
    if (const auto r = http_builder.add_request_handler<HttpMethod::GET>("/json/:count", json_handler); !r) {
        std::cerr << r.error().message << '\n';
        return EXIT_FAILURE;
    }

    auto http_server = http_builder.build();
    if (!http_server) {
        std::cerr << http_server.error().message << '\n';
        return EXIT_FAILURE;
    }
    if (const auto r = (*http_server)->start(); !r) {
        std::cerr << r.error().message << '\n';
        return EXIT_FAILURE;
    }

    // Optional HTTPS/1.1 listener on 0.0.0.0:8081 when /certs is mounted
    std::unique_ptr<galay::http::HttpsServer> https_server;
    const std::string cert_path = "/certs/server.crt";
    const std::string key_path = "/certs/server.key";
    if (std::filesystem::exists(cert_path) && std::filesystem::exists(key_path)) {
        galay::http::HttpsServerBuilder<> https_builder;
        https_builder.host("0.0.0.0")
            .port(8081)
            .backlog(65535)
            .cert_path(cert_path)
            .key_path(key_path);
        if (const auto r = https_builder.add_request_handler<HttpMethod::GET, HttpMethod::POST>("/baseline11", baseline); !r) {
            std::cerr << r.error().message << '\n';
            return EXIT_FAILURE;
        }
        if (const auto r = https_builder.add_request_handler<HttpMethod::GET>("/json/:count", json_handler); !r) {
            std::cerr << r.error().message << '\n';
            return EXIT_FAILURE;
        }
        if (const auto r = https_builder.add_request_handler<HttpMethod::POST>("/echo", echo_handler); !r) {
            std::cerr << r.error().message << '\n';
            return EXIT_FAILURE;
        }

        auto built = https_builder.build();
        if (!built) {
            std::cerr << built.error().message << '\n';
            return EXIT_FAILURE;
        }
        https_server = std::move(*built);
        if (const auto r = https_server->start(); !r) {
            std::cerr << r.error().message << '\n';
            return EXIT_FAILURE;
        }
    }

    int signal_number{};
    if (const int error = sigwait(&signals, &signal_number); error != 0) {
        std::cerr << "sigwait: " << std::system_category().message(error) << '\n';
        return EXIT_FAILURE;
    }
    return EXIT_SUCCESS;
}
