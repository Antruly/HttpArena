import 'package:dox_core/dox_core.dart';
import 'package:httparena_dox/config/app.dart';

void main() async {
  Dox().initialize(appConfig);
  await Dox().startServer();
}
