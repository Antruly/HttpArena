import 'package:dox_core/dox_core.dart';
import 'package:dox_view/dox_view.dart';
import 'package:httparena_dox/app/models/fortune/fortune.model.dart';
import 'package:httparena_dox/app/models/item/item.model.dart';
import 'package:httparena_dox/app/serializers/item.serializer.dart';

@Inject()
class DatabaseController {
  /// GET /async-db?min=10&max=50&limit=50
  Future<Map<String, dynamic>> items(DoxRequest req) async {
    try {
      List<Item> items = await Item()
          .whereBetween('price', <int>[
            req.integer('min', 10),
            req.integer('max', 50),
          ])
          .limit(req.integer('limit', 50).clamp(1, 50))
          .get();
      return <String, dynamic>{
        'items': ItemSerializer(items),
        'count': items.length,
      };
    } catch (err) {
      return <String, dynamic>{'items': <dynamic>[], 'count': 0};
    }
  }

  /// GET /fortunes, rendered by the dox_view template engine.
  Future<DoxResponse> fortunes(DoxRequest req) async {
    List<Fortune> list = await Fortune().get();
    list.add(
      Fortune()
        ..id = 0
        ..message = 'Additional fortune added at request time.',
    );
    list.sort(_byMessage);
    return view(req, 'fortunes', <String, dynamic>{'fortunes': list});
  }

  /// Ordinal order, not locale order.
  static int _byMessage(Fortune a, Fortune b) {
    return a.message!.compareTo(b.message!);
  }
}
