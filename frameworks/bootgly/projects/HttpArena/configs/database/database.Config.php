<?php

use Bootgly\API\Environment\Configs\Config;
use Bootgly\API\Environment\Configs\Config\Types;


// ! HttpArena hands the database as `DATABASE_URL` and the pool budget as `DATABASE_MAX_CONN`
$URL = parse_url((string) getenv('DATABASE_URL')) ?: [];
// ? The budget is for the whole server: each worker owns its own pool
$workers = max(1, (int) shell_exec('nproc'));
$pool = max(1, (int) ceil((int) (getenv('DATABASE_MAX_CONN') ?: 256) / $workers));

return new Config(scope: 'database')
   ->Enabled->bind(key: 'DB_ENABLED', default: getenv('DATABASE_URL') !== false, cast: Types::Boolean)
   ->Default->bind(key: '', default: 'pgsql')
   ->Connections
      ->PostgreSQL
         ->Driver->bind(key: '', default: 'pgsql')
         ->Host->bind(key: '', default: $URL['host'] ?? '127.0.0.1')
         ->Port->bind(key: '', default: $URL['port'] ?? 5432, cast: Types::Integer)
         ->Database->bind(key: '', default: ltrim($URL['path'] ?? '/benchmark', '/'))
         ->Username->bind(key: '', default: $URL['user'] ?? 'bench')
         ->Password->bind(key: '', default: $URL['pass'] ?? 'bench')
         ->Pool
            ->Max->bind(key: '', default: $pool, cast: Types::Integer);
