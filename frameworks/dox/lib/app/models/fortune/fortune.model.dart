import 'package:dox_orm/dox_orm.dart';

part 'fortune.model.g.dart';

/// One row of the `fortune` table.
@DoxModel(table: 'fortune', timestamps: false)
class Fortune extends FortuneGenerator {
  @Column()
  String? message;
}
