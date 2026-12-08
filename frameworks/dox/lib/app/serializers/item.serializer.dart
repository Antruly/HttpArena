import 'package:dox_core/dox_core.dart';
import 'package:httparena_dox/app/models/item/item.model.dart';

part 'item.serializer.g.dart';

/// An item of GET /async-db, with its rating as an object.
@Serialize()
class ItemSerializer extends Serializer<Item> {
  ItemSerializer(super.data);

  @override
  Map<String, dynamic> convert(Item m) {
    return <String, dynamic>{
      'id': m.id,
      'name': m.name,
      'category': m.category,
      'price': m.price,
      'quantity': m.quantity,
      'active': m.active,
      'tags': m.tags,
      'rating': <String, dynamic>{
        'score': m.ratingScore,
        'count': m.ratingCount,
      },
    };
  }
}
