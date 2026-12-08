#pragma once

#include <cerrno>
#include <cstdint>
#include <fcntl.h>
#include <memory>
#include <limits>
#include <string>
#include <sys/stat.h>
#include <unordered_map>
#include <unistd.h>

namespace http::arena
{
inline constexpr std::size_t STATIC_CACHE_MAX_FILE_SIZE = 4 * 1024 * 1024;
inline constexpr std::size_t STATIC_CACHE_MAX_ENTRIES = 65536;

struct static_file_blob
{
    std::string content;
    std::int64_t mtime_sec = 0;
    std::int64_t mtime_nsec = 0;
    std::uint64_t size = 0;
};

inline std::int64_t static_file_mtime_sec(const struct stat &st)
{
#if defined(__APPLE__)
    return st.st_mtimespec.tv_sec;
#else
    return st.st_mtim.tv_sec;
#endif
}

inline std::int64_t static_file_mtime_nsec(const struct stat &st)
{
#if defined(__APPLE__)
    return st.st_mtimespec.tv_nsec;
#else
    return st.st_mtim.tv_nsec;
#endif
}

inline bool same_static_file_version(const struct stat &a, const struct stat &b)
{
    return a.st_size == b.st_size && static_file_mtime_sec(a) == static_file_mtime_sec(b) &&
           static_file_mtime_nsec(a) == static_file_mtime_nsec(b);
}

inline bool same_static_file_version(const static_file_blob &blob, const struct stat &st)
{
    return blob.size == static_cast<std::uint64_t>(st.st_size) &&
           blob.mtime_sec == static_file_mtime_sec(st) &&
           blob.mtime_nsec == static_file_mtime_nsec(st);
}

inline std::shared_ptr<const static_file_blob> load_static_file(const std::string &path)
{
    thread_local std::unordered_map<std::string, std::shared_ptr<const static_file_blob>> cache;

    struct stat st {};
    if (::stat(path.c_str(), &st) != 0 || !S_ISREG(st.st_mode))
    {
        cache.erase(path);
        return {};
    }

    if (const auto it = cache.find(path); it != cache.end())
    {
        if (same_static_file_version(*it->second, st))
        {
            return it->second;
        }
        cache.erase(it);
    }

    const int fd = ::open(path.c_str(), O_RDONLY | O_CLOEXEC);
    if (fd < 0)
    {
        return {};
    }

    auto blob = std::make_shared<static_file_blob>();
    bool valid = false;
    struct stat opened {};
    if (::fstat(fd, &opened) == 0 && S_ISREG(opened.st_mode) &&
        same_static_file_version(st, opened))
    {
        blob->mtime_sec = static_file_mtime_sec(opened);
        blob->mtime_nsec = static_file_mtime_nsec(opened);
        blob->size = static_cast<std::uint64_t>(opened.st_size);
        if (blob->size <= static_cast<std::uint64_t>(std::numeric_limits<std::size_t>::max()))
        {
            blob->content.resize(static_cast<std::size_t>(blob->size));
            std::size_t offset = 0;
            while (offset < blob->content.size())
            {
                const auto count = ::read(fd, blob->content.data() + offset, blob->content.size() - offset);
                if (count > 0)
                {
                    offset += static_cast<std::size_t>(count);
                }
                else if (count < 0 && errno == EINTR)
                {
                    continue;
                }
                else
                {
                    break;
                }
            }
            struct stat finished {};
            valid = offset == blob->content.size() && ::fstat(fd, &finished) == 0 &&
                    same_static_file_version(*blob, finished);
        }
    }
    ::close(fd);

    if (!valid)
    {
        return {};
    }
    if (blob->size <= STATIC_CACHE_MAX_FILE_SIZE)
    {
        if (cache.size() >= STATIC_CACHE_MAX_ENTRIES)
        {
            cache.clear();
        }
        cache.emplace(path, blob);
    }
    return blob;
}
} // namespace http::arena
