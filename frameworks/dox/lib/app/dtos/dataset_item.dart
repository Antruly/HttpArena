import 'package:dox_core/dox_core.dart';

part 'dataset_item.g.dart';

/// The rating of an item.
@Dto()
class Rating {
  final int score;
  final int count;

  const Rating({required this.score, required this.count});

  static const DtoSchema<Rating> schema = $RatingDto;
}

/// One item of the dataset, with its total for a multiplier.
@Dto()
class DatasetItem {
  final int id;
  final String name;
  final String category;
  final int price;
  final int quantity;
  final bool active;
  final List<String> tags;
  final Rating rating;
  final int total;

  const DatasetItem({
    required this.id,
    required this.name,
    required this.category,
    required this.price,
    required this.quantity,
    required this.active,
    required this.tags,
    required this.rating,
    this.total = 0,
  });

  static const DtoSchema<DatasetItem> schema = $DatasetItemDto;
}

/// The response of GET /json/{count}.
@Dto()
class ItemList {
  final List<DatasetItem> items;
  final int count;

  const ItemList({required this.items, required this.count});

  static const DtoSchema<ItemList> schema = $ItemListDto;
}
