import 'dart:io';

import 'package:dox_core/dox_core.dart';
import 'package:httparena_dox/app/dtos/dataset_item.dart';

/// The items of the dataset file, with a total for a multiplier.
@Inject()
class DatasetService {
  DatasetService([this.path = '/data/dataset.json']);

  final String path;

  /// Read once per isolate, on first use. The total is 0 here.
  late final List<DatasetItem> _items = _load();

  List<DatasetItem> _load() {
    try {
      List<dynamic> list =
          JSON.parse(File(path).readAsBytesSync()) as List<dynamic>;
      return <DatasetItem>[
        for (Map<String, dynamic> item in list.cast<Map<String, dynamic>>())
          DatasetItem.schema.fromMap(item),
      ];
    } catch (err) {
      return <DatasetItem>[];
    }
  }

  /// The first [count] items, each with `total = price * quantity * m`.
  List<DatasetItem> take(int count, int m) {
    int n = count.clamp(0, _items.length);
    // a list of a fixed length: it does not grow while it is filled
    return List<DatasetItem>.generate(n, (int i) {
      DatasetItem item = _items[i];
      return DatasetItem(
        id: item.id,
        name: item.name,
        category: item.category,
        price: item.price,
        quantity: item.quantity,
        active: item.active,
        tags: item.tags,
        rating: item.rating,
        total: item.price * item.quantity * m,
      );
    }, growable: false);
  }
}
