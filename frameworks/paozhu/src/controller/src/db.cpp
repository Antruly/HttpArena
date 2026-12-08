#include "httppeer.h"
#include "orm_query.h"
#include "func.h"
#include "arena_json.h"
#include "json_reflect_headers.h"

#include <algorithm>
#include <array>
#include <charconv>
#include <cstdint>
#include <memory>
#include <mutex>
#include <string>
#include <string_view>
#include <variant>
#include <vector>

namespace
{
    const std::string PG_DB_TAG = "pg";

    // SQL 是固定文本：提到文件级静态，避免每请求构造超 SSO 的 std::string（堆分配）。
    // prepared 缓存按 SQL 文本哈希，静态串内容不变，缓存键同样稳定。
    const std::string SQL_ITEMS_BY_PRICE =
        "SELECT id,name,category,price,quantity,active,tags,rating_score,rating_count "
        "FROM items WHERE price BETWEEN $1 AND $2 LIMIT $3";
    const std::string SQL_FORTUNES = "SELECT id,message FROM fortune";

    // 只缓存线程私有的 tag 解析结果；不缓存 db_conn，也不缓存其中的查询连接。
    // 每个协程帧仍创建独立的 db_conn，per_ioc_thread_num=2 时不存在共享请求状态。
    struct pg_db_binding
    {
        std::string dbtag;
        std::shared_ptr<orm::orm_conn_pool> conn_obj;
        orm::DB_TYPE db_type = orm::DB_TYPE::POSTGRESQL;
        bool ready = false;
    };

    void bind_cached_pg(orm::db_conn &link)
    {
        thread_local pg_db_binding binding;
        if (binding.ready)
        {
            link.dbtag   = binding.dbtag;
            link.conn_obj = binding.conn_obj;
            link.db_type  = binding.db_type;
            return;
        }

        link.select_db(PG_DB_TAG);
        if (link.conn_obj && link.db_type == orm::DB_TYPE::POSTGRESQL)
        {
            binding.dbtag    = link.dbtag;
            binding.conn_obj = link.conn_obj;
            binding.db_type  = link.db_type;
            binding.ready    = true;
        }
    }

    std::unique_ptr<orm::db_conn> make_pg_conn()
    {
        auto link = std::make_unique<orm::db_conn>();
        bind_cached_pg(*link);
        return link;
    }

    // 行视图：message 指向结果集缓冲区，排序和渲染期间不拷贝。
    struct fortune_view
    {
        long long id = 0;
        std::string_view message;
    };

    void respond_db_error(const std::shared_ptr<http::httppeer> &peer, std::string_view message)
    {
        peer->type("text/plain; charset=utf-8");
        peer->status(503);
        peer->output = std::string(message);
    }

    void append_int(std::string &out, std::int64_t value)
    {
        char buffer[32];
        const auto result = std::to_chars(buffer, buffer + sizeof(buffer), value);
        out.append(buffer, static_cast<std::size_t>(result.ptr - buffer));
    }

    // One row of SQL_ITEMS_BY_PRICE as paozhu's driver decodes it
    // (pg_wire_result::decode_row): integers and booleans as int64, text and
    // jsonb as their text. The tags jsonb is parsed with paozhu's obj_val.
    bool to_item(const std::vector<orm::col_value_variant> &row, http::arena_db_item_t &item)
    {
        if (row.size() != 9)
        {
            return false;
        }
        const auto *id           = std::get_if<std::int64_t>(&row[0]);
        const auto *name         = std::get_if<std::string_view>(&row[1]);
        const auto *category     = std::get_if<std::string_view>(&row[2]);
        const auto *price        = std::get_if<std::int64_t>(&row[3]);
        const auto *quantity     = std::get_if<std::int64_t>(&row[4]);
        const auto *active       = std::get_if<std::int64_t>(&row[5]);
        const auto *tags         = std::get_if<std::string_view>(&row[6]);
        const auto *rating_score = std::get_if<std::int64_t>(&row[7]);
        const auto *rating_count = std::get_if<std::int64_t>(&row[8]);
        if (!id || !name || !category || !price || !quantity || !active || !tags || !rating_score ||
            !rating_count)
        {
            return false;
        }
        http::obj_val tag_list;
        tag_list.from_json(std::string(*tags));
        if (!tag_list.is_array())
        {
            return false;
        }
        item.id       = static_cast<int>(*id);
        item.name     = *name;
        item.category = *category;
        item.price    = static_cast<int>(*price);
        item.quantity = static_cast<int>(*quantity);
        item.active   = *active != 0;
        item.tags.reserve(tag_list.size());
        for (unsigned int t = 0; t < tag_list.size(); ++t)
        {
            item.tags.push_back(tag_list[t].to_string());
        }
        item.rating.score = static_cast<int>(*rating_score);
        item.rating.count = static_cast<int>(*rating_count);
        return true;
    }

    class params_pool
    {
      public:
        std::vector<http::obj_val> &acquire()
        {
            std::lock_guard lock(mutex_);
            if (free_.empty())
            {
                all_.push_back(std::make_unique<std::vector<http::obj_val>>());
                free_.push_back(all_.back().get());
            }
            std::vector<http::obj_val> *p = free_.back();
            free_.pop_back();
            return *p;
        }
        void release(std::vector<http::obj_val> &v) noexcept
        {
            v.clear();
            std::lock_guard lock(mutex_);
            free_.push_back(&v);
        }

      private:
        std::mutex mutex_;
        std::vector<std::unique_ptr<std::vector<http::obj_val>>> all_;
        std::vector<std::vector<http::obj_val> *> free_;
    };

    params_pool &request_params()
    {
        static params_pool pool;
        return pool;
    }

    class params_guard
    {
      public:
        // 成员声明顺序与初始化顺序一致（params 在前），避免 -Wreorder。
        explicit params_guard(params_pool &pool) : params(pool.acquire()), pool_(pool) {}
        ~params_guard() { pool_.release(params); }
        params_guard(const params_guard &)            = delete;
        params_guard &operator=(const params_guard &) = delete;

        std::vector<http::obj_val> &params;

      private:
        params_pool &pool_;
    };

    void render_fortunes(std::string &out, std::vector<fortune_view> &rows)
    {
        rows.push_back(fortune_view{0, "Additional fortune added at request time."});
        std::sort(rows.begin(), rows.end(), [](const fortune_view &a, const fortune_view &b) {
            return a.message < b.message;  // byte-ordinal, same as std::string::compare
        });

        out.clear();
        out.reserve(rows.size() * 140 + 256);
        out += "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Fortunes</title></head>";
        out += "<body><table><tr><th>id</th><th>message</th></tr>";
        for (const fortune_view &r : rows)
        {
            out += "<tr><td>";
            append_int(out, r.id);
            out += "</td><td>";
            http::html_escape(out, r.message);
            out += "</td></tr>";
        }
        out += "</table></body></html>";
    }
}  // namespace

namespace http
{
//@urlpath(null,async-db)
asio::awaitable<std::string> async_db(std::shared_ptr<httppeer> peer)
{
    peer->type("application/json");

    // get is already parsed from the querystring; const operator[] returns a
    // static nil for an absent key (no insert). to_int() yields 0 for nil, so
    // is_null() preserves the 10/50/50 defaults for absent params.
    const obj_val &g = peer->get;
    const long long min_price = g["min"].is_null() ? 10 : g["min"].to_int();
    const long long max_price = g["max"].is_null() ? 50 : g["max"].to_int();
    long long limit           = g["limit"].is_null() ? 50 : g["limit"].to_int();
    if (limit < 1) limit = 1;
    if (limit > 50) limit = 50;

    // 预处理：参数绑定，驱动按连接缓存 statement，池化连接跨请求复用 warm 路径。
    // PG 直接用 $n 占位符，框架不再做 ? -> $n 转换。
    // params 从跨线程池租用（容量复用），协程结束才归还——重试路径挂起后还要读它。
    const std::string &sql = SQL_ITEMS_BY_PRICE;
    params_guard leased_params(request_params());
    std::vector<http::obj_val> &params = leased_params.params;
    params.emplace_back(min_price);
    params.emplace_back(max_price);
    params.emplace_back(limit);

    // 整取：先把所有行读进结果集、连接随即归还，再解码渲染；渲染阶段不再占用连接。
    // Rows go into arena_db_item_t (libs/types/arena_json.h) and the body is
    // serialized by json_encode, paozhu's generated serializer.
    http::arena_db_t body;
    try
    {
        auto link = make_pg_conn();
        orm::pg_wire_result rs;
        orm::pg_prepared_weak_ptr used;

        co_await link->async_query_prepared_wire_all(sql, params, {}, rs, used);
        if (link->iserror || !link->error_msg.empty())
        {
            respond_db_error(peer, "database query failed");
            co_return "";
        }

        std::vector<orm::col_value_variant> row;
        std::vector<std::string> row_backing;
        body.items.reserve(rs.row_count());
        for (std::size_t i = 0; i < rs.row_count(); ++i)
        {
            http::arena_db_item_t item;
            if (!rs.decode_row(i, row, row_backing) || !to_item(row, item))
            {
                respond_db_error(peer, "database query failed: row");
                co_return "";
            }
            body.items.push_back(std::move(item));
        }
    }
    catch (const std::exception &)
    {
        respond_db_error(peer, "database query failed");
        co_return "";
    }

    body.count   = static_cast<int>(body.items.size());
    peer->output = json_encode(body);
    co_return "";
}

//@urlpath(null,fortunes)
asio::awaitable<std::string> fortunes(std::shared_ptr<httppeer> peer)
{
    peer->type("text/html; charset=utf-8");

    // 整取：co_await 返回时连接已归还；排序和 HTML 渲染只读结果集缓冲区，
    // message 不再逐行拷贝。reserve(row_count + 1) 给下面追加的运行时行留位。
    try
    {
        auto link = make_pg_conn();
        orm::pg_wire_result rs;
        orm::pg_prepared_weak_ptr used;

        co_await link->async_query_prepared_wire_all(SQL_FORTUNES, {}, {}, rs, used);
        if (link->iserror || !link->error_msg.empty())
        {
            respond_db_error(peer, "database query failed");
            co_return "";
        }
        static constexpr std::array<std::uint32_t, 2> oids = {23, 25};
        if (rs.col_names.size() != 2 || rs.col_oids.size() != 2 || rs.col_formats.size() != 2 ||
            rs.col_names[0] != "id" || rs.col_names[1] != "message" ||
            !std::equal(rs.col_oids.begin(), rs.col_oids.end(), oids.begin()) ||
            (rs.col_formats[0] != 0 && rs.col_formats[0] != 1) || rs.col_formats[1] != 0 ||
            rs.row_count() == 0)
        {
            respond_db_error(peer, "database query failed: schema or empty fortune");
            co_return "";
        }

        thread_local std::vector<fortune_view> rows;
        rows.clear();
        rows.reserve(rs.row_count() + 1);
        std::vector<orm::col_value_variant> row;
        std::vector<std::string> row_backing;
        for (std::size_t i = 0; i < rs.row_count(); ++i)
        {
            const std::int64_t *id         = nullptr;
            const std::string_view *message = nullptr;
            if (rs.decode_row(i, row, row_backing) && row.size() == 2)
            {
                id      = std::get_if<std::int64_t>(&row[0]);
                message = std::get_if<std::string_view>(&row[1]);
            }
            if (!id || !message)
            {
                respond_db_error(peer, "database query failed: fortune row");
                co_return "";
            }
            rows.push_back(fortune_view{*id, *message});
        }
        render_fortunes(peer->output, rows);
    }
    catch (const std::exception &)
    {
        respond_db_error(peer, "database query failed");
        co_return "";
    }
    co_return "";
}
}  // namespace http
