import 'dart:typed_data';

/// Idiomatic Dart/Flutter helpers for converting native Dart values
/// (`null`, `bool`, `int`, `BigInt`, `String`, `Uint8List`, `List`, `Map`)
/// into Moonproof runtime values.
///
/// After running `flutter_rust_bridge_codegen generate`, wire these helpers
/// to `lib/src/generated/api/chain.dart`'s `RuntimeValue` union.
sealed class MoonproofValue {
  const MoonproofValue();

  factory MoonproofValue.fromDynamic(Object? value) {
    if (value == null) return const MoonproofNull();
    if (value is MoonproofValue) return value;
    if (value is bool) return MoonproofBool(value);
    if (value is int) return MoonproofInt(value.toString());
    if (value is BigInt) return MoonproofInt(value.toString());
    if (value is Uint8List) return MoonproofBytes(value);
    if (value is String) return MoonproofStr(value);
    if (value is List) {
      return MoonproofArray(
        value.map(MoonproofValue.fromDynamic).toList(growable: false),
      );
    }
    if (value is Map) {
      return MoonproofObject({
        for (final entry in value.entries)
          entry.key.toString(): MoonproofValue.fromDynamic(entry.value),
      });
    }
    throw ArgumentError('Unsupported Moonproof value type: ${value.runtimeType}');
  }

  Object? toNative();
}

final class MoonproofNull extends MoonproofValue {
  const MoonproofNull();
  @override
  Object? toNative() => null;
}

final class MoonproofBool extends MoonproofValue {
  const MoonproofBool(this.value);
  final bool value;
  @override
  bool toNative() => value;
}

final class MoonproofInt extends MoonproofValue {
  const MoonproofInt(this.decimal);
  final String decimal;
  BigInt get asBigInt => BigInt.parse(decimal);
  int get asInt => int.parse(decimal);
  @override
  BigInt toNative() => asBigInt;
}

final class MoonproofBytes extends MoonproofValue {
  const MoonproofBytes(this.bytes);
  final Uint8List bytes;
  @override
  Uint8List toNative() => bytes;
}

final class MoonproofStr extends MoonproofValue {
  const MoonproofStr(this.value);
  final String value;
  @override
  String toNative() => value;
}

final class MoonproofArray extends MoonproofValue {
  const MoonproofArray(this.items);
  final List<MoonproofValue> items;
  @override
  List<Object?> toNative() => items.map((e) => e.toNative()).toList(growable: false);
}

final class MoonproofObject extends MoonproofValue {
  const MoonproofObject(this.entries);
  final Map<String, MoonproofValue> entries;
  @override
  Map<String, Object?> toNative() => {
        for (final entry in entries.entries) entry.key: entry.value.toNative(),
      };
}
