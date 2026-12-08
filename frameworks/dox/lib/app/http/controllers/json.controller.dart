import 'package:dox_core/dox_core.dart';
import 'package:httparena_dox/app/dtos/dataset_item.dart';
import 'package:httparena_dox/app/services/dataset.service.dart';

@Inject()
class JsonController {
  JsonController(this.dataset);

  final DatasetService dataset;

  /// GET /json/{count}?m=N
  ItemList items(DoxRequest req) {
    int count = int.tryParse('${req.param['count']}') ?? 0;
    List<DatasetItem> items = dataset.take(count, req.integer('m', 1));
    return ItemList(items: items, count: items.length);
  }
}
