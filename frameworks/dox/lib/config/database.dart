import 'package:dox_orm/dox_orm.dart';
import 'package:httparena_dox/config/env.dart';

DatabaseConfig databaseConfig = DatabaseConfig(
  connection: 'postgres',
  connections: <String, ConnectionConfig>{
    'postgres': ConnectionConfig.fromUrl(
      env.databaseUrl,
      extra: <String, dynamic>{
        // All isolates share one pool, so this is the total for the app.
        'maxConnectionCount': env.databaseMaxConn,
        'sslWarning': false,
      },
    ),
  },
);
