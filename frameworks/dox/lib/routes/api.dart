import 'package:dox_core/dox_core.dart';
import 'package:httparena_dox/app/http/controllers/baseline.controller.dart';
import 'package:httparena_dox/app/http/controllers/database.controller.dart';
import 'package:httparena_dox/app/http/controllers/json.controller.dart';

class ApiRouter extends Router {
  ApiRouter(this.baseline, this.json, this.database);

  final BaselineController baseline;
  final JsonController json;
  final DatabaseController database;

  @override
  void register() {
    Route.get('/baseline11', baseline.querySum);
    Route.post('/baseline11', baseline.sum);
    Route.get('/baseline2', baseline.querySum);
    Route.post('/echo', baseline.echo);
    Route.get('/pipeline', baseline.pipeline);
    Route.get('/delay/{ms}', baseline.delay);
    Route.get('/json/{count}', json.items);
    Route.get('/async-db', database.items);
    Route.get('/fortunes', database.fortunes);

    /// The files that the runner mounts, read from the disk per request.
    /// A client that accepts br or gzip gets the `.br` or `.gz` file.
    Route.staticFiles('/static', '/data/static', precompressed: true);
  }
}
