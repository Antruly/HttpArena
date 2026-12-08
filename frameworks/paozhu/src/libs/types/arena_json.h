#ifndef LIBS_TYPES_ARENA_JSON_H
#define LIBS_TYPES_ARENA_JSON_H
#include <string>
#include <vector>

// The /json and /async-db bodies as paozhu JSON reflection types. The image
// build runs `paozhu_cli json`, paozhu's generator: it writes
// arena_json_jsonreflect.cpp next to this file, with json_encode and
// json_decode for every annotated struct, and declares them in
// common/json_reflect_headers.h. Integers are int: the generator reads
// `long long` only after `unsigned`.

namespace http
{
//@reflect json to_json from_json
struct arena_item_t
{
  int id = 0;
  std::string name;
  std::string category;
  int price = 0;
  int quantity = 0;
  bool active = false;
  std::vector<std::string> tags;
  struct arena_rating_t
  {
    int score = 0;
    int count = 0;
  } rating;
  int total = 0;
};

//@reflect json to_json from_json
struct arena_json_t
{
  std::vector<arena_item_t> items;
  int count = 0;
};

//@reflect json to_json from_json
struct arena_db_item_t
{
  int id = 0;
  std::string name;
  std::string category;
  int price = 0;
  int quantity = 0;
  bool active = false;
  std::vector<std::string> tags;
  struct arena_db_rating_t
  {
    int score = 0;
    int count = 0;
  } rating;
};

//@reflect json to_json from_json
struct arena_db_t
{
  std::vector<arena_db_item_t> items;
  int count = 0;
};

}// namespace http
#endif
