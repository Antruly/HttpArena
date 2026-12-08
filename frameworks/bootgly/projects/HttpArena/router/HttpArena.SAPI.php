<?php

namespace HttpArena\router;


use const GET;
use const JSON_UNESCAPED_SLASHES;
use const JSON_UNESCAPED_UNICODE;
use const POST;
use function count;
use function file_get_contents;
use function is_array;
use function is_numeric;
use function json_decode;
use function json_encode;
use function max;
use function min;
use Generator;
use Throwable;

use Bootgly\WPI\Nodes\HTTP_Server_CLI\Request;
use Bootgly\WPI\Nodes\HTTP_Server_CLI\Response;
use Bootgly\WPI\Nodes\HTTP_Server_CLI\Router;
use Bootgly\WPI\Nodes\HTTP_Server_CLI\Router\Middlewares\Compression;


// ! The 50-item dataset HttpArena mounts, read once per worker
$Dataset = json_decode((string) @file_get_contents('/data/dataset.json'), true);
$Dataset = is_array($Dataset) ? $Dataset : [];

// # Integer query parameter, with a default
$Integer = static function (Request $Request, string $name, int $default): int {
   $value = $Request->queries[$name] ?? null;

   return is_numeric($value) ? (int) $value : $default;
};

$Compression = new Compression;

return static function (Request $Request, Response $Response, Router $Router) use ($Dataset, $Integer, $Compression): Generator
{
   yield $Router->route('/pipeline', function (Request $Request, Response $Response) {
      return $Response->Plaintext->send('ok');
   }, GET);

   yield $Router->route('/baseline11', function (Request $Request, Response $Response) {
      $sum = 0;
      foreach ($Request->queries as $value) {
         $sum += (int) $value;
      }

      // ? POST adds the body (Content-Length or chunked)
      if ($Request->method === 'POST') {
         $sum += (int) $Request->input;
      }

      return $Response->Plaintext->send((string) $sum);
   }, [GET, POST]);

   // # 8gbit (:8081): the body comes back verbatim, Content-Length or chunked
   yield $Router->route('/echo', function (Request $Request, Response $Response) {
      return $Response(headers: ['Content-Type' => 'application/octet-stream'], body: $Request->input);
   }, POST);

   yield $Router->route('/json/:count<int>', function (Request $Request, Response $Response) use ($Dataset, $Integer) {
      $count = max(0, min(50, (int) $this->Params->count));
      $multiplier = $Integer($Request, 'm', 1);

      $Items = [];
      for ($i = 0; $i < $count; $i++) {
         $Item = $Dataset[$i];
         $Item['total'] = $Item['price'] * $Item['quantity'] * $multiplier;
         $Items[] = $Item;
      }

      return $Response->JSON->send(
         json_encode(['items' => $Items, 'count' => $count], JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES)
      );
   }, GET, middlewares: [$Compression]);

   yield $Router->route('/async-db', function (Request $Request, Response $Response) use ($Integer) {
      $min = $Integer($Request, 'min', 10);
      $max = $Integer($Request, 'max', 50);
      $limit = max(1, min(50, $Integer($Request, 'limit', 50)));

      return $Response->defer(function (Response $Response) use ($min, $max, $limit): void {
         try {
            $Result = $Response->Database->fetch(
               'SELECT id, name, category, price, quantity, active, tags, rating_score, rating_count'
               . ' FROM items WHERE price BETWEEN $1 AND $2 LIMIT $3',
               [$min, $max, $limit]
            );

            $Items = [];
            foreach ($Result->rows as $row) {
               $Items[] = [
                  'id' => (int) $row['id'],
                  'name' => $row['name'],
                  'category' => $row['category'],
                  'price' => (int) $row['price'],
                  'quantity' => (int) $row['quantity'],
                  'active' => $row['active'] === true || $row['active'] === 't',
                  'tags' => is_array($row['tags']) ? $row['tags'] : json_decode((string) $row['tags'], true),
                  'rating' => ['score' => (int) $row['rating_score'], 'count' => (int) $row['rating_count']],
               ];
            }

            $Response->JSON->send(
               json_encode(['items' => $Items, 'count' => count($Items)], JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES)
            );
         }
         catch (Throwable $Throwable) {
            $Response(code: 500, body: $Throwable->getMessage());
         }
      });
   }, GET);

   yield $Router->route('/*', function (Request $Request, Response $Response) {
      return $Response(code: 404, body: 'Not Found');
   });
};
