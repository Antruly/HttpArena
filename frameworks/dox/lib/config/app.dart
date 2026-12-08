import 'dart:io';

import 'package:dox_core/dox_core.dart';
import 'package:httparena_dox/config/env.dart';
import 'package:httparena_dox/constants/http_ports.dart';
import 'package:httparena_dox/generated/container.g.dart';
import 'package:httparena_dox/generated/dtos.g.dart';

/// The certificate that the runner mounts for the TLS tests.
TlsOptions _tls = TlsOptions(
  certificatePath: env.tlsCert,
  keyPath: env.tlsKey,
);

AppConfig appConfig = AppConfig(
  appKey: 'httparenahttparenahttparena12345',

  /// One process serves all the ports. 8080 speaks plain HTTP/1.1.
  serverPort: HttpPorts.http1,

  /// The other ports, each with its own settings: 8082 is h2c, 8081 is
  /// TLS with HTTP/1.1 only, 8443 is TLS that also speaks HTTP/2. The
  /// TLS ports are off when no certificate is mounted.
  ports: <PortConfig>[
    PortConfig(HttpPorts.h2c, http2: true),
    if (File(env.tlsCert).existsSync()) ...<PortConfig>[
      PortConfig(HttpPorts.tlsHttp1, tls: _tls),
      PortConfig(HttpPorts.tlsHttp2, http2: true, tls: _tls),
    ],
  ],

  /// gzip a response on a Rust thread when the client asks for gzip.
  compress: true,

  /// One isolate group per core: each isolate has its own heap and GC.
  flags: CoreFlags(isolateGroups: true),

  /// Every @Inject class, router, provider and @Serialize() writer,
  /// from lib/generated/container.g.dart (made by build_runner).
  container: registerContainer,

  /// Every @Dto, from lib/generated/dtos.g.dart (made by build_runner).
  dtos: dtos,
);
