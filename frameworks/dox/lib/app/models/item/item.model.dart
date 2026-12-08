import 'package:dox_orm/dox_orm.dart';

part 'item.model.g.dart';

/// One row of the `items` table.
@DoxModel(table: 'items', timestamps: false)
class Item extends ItemGenerator {
  @Column()
  String? name;

  @Column()
  String? category;

  @Column()
  int? price;

  @Column()
  int? quantity;

  @Column()
  bool? active;

  /// a JSONB array of texts
  @Column()
  List<dynamic>? tags;

  @Column(name: 'rating_score')
  int? ratingScore;

  @Column(name: 'rating_count')
  int? ratingCount;
}
