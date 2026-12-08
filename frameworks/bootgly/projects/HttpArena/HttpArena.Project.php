<?php

namespace HttpArena;


use function getenv;
use function is_readable;
use function max;
use function proc_close;
use function proc_open;
use function shell_exec;

use Bootgly\API\Endpoints\Server\Modes;
use Bootgly\API\Projects\Project;
use Bootgly\WPI\Nodes\HTTP_Server_CLI;
use Bootgly\WPI\Nodes\HTTP_Server_CLI\Configs as ServerConfigs;
use Bootgly\WPI\Nodes\HTTP_Server_CLI\Events;
use Bootgly\WPI\Nodes\HTTP_Server_CLI\Response\Configs as ResponseConfigs;
use Bootgly\WPI\Nodes\HTTP_Server_CLI\Response\Resources\Database;


return new Project(
   name: 'HttpArena',
   description: 'Bootgly HTTP Server CLI entry of the HttpArena benchmark',
   version: '1.0.0',
   author: 'Bootgly',
   exportable: false,

   boot: function (array $arguments = [], array $options = []): void {
      // ! The certificate pair HttpArena mounts for the TLS profiles (json-tls, 8gbit)
      $certificate = '/certs/server.crt';
      $key = '/certs/server.key';
      // # `HTTPARENA_TLS=1` selects the HTTPS instance on :8081; anything else, plain :8080
      $secure = getenv('HTTPARENA_TLS') === '1';

      // ? The plain instance launches the HTTPS one as a daemon when the pair is mounted
      if ($secure === false && is_readable($certificate) && is_readable($key)) {
         $Process = proc_open(
            ['bootgly', 'project', 'HttpArena', 'start'],
            [],
            $pipes,
            null,
            ['HTTPARENA_TLS' => '1'] + getenv()
         );
         if ($Process !== false) {
            proc_close($Process);
         }
      }

      // # `start -f` keeps the server in the foreground, as a container needs
      $Server = new HTTP_Server_CLI(isset($options['f']) ? Modes::Foreground : Modes::Daemon);

      $Server
         ->configure(
            new ServerConfigs(
               host: '0.0.0.0',
               port: $secure ? 8081 : 8080,
               // # One worker per available core
               workers: max(1, (int) shell_exec('nproc')),
               secure: $secure
                  ? [
                     'local_cert' => $certificate,
                     'local_pk' => $key,
                     'verify_peer' => false,
                     // # HTTP/1.1 only on :8081
                     'alpn_protocols' => 'http/1.1',
                  ]
                  : null,
            ),
            new ResponseConfigs(
               Resources: ['Database' => Database::provide(__DIR__ . '/configs/')]
            )
         )
         ->on(Events::RequestReceived, require __DIR__ . '/router/HttpArena.SAPI.php')
         ->start();
   }
);
