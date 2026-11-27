// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'crypto.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// dart format off
T _$identity<T>(T value) => value;

/// @nodoc
mixin _$TxActionDto {
  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType && other is TxActionDto);
  }

  @override
  int get hashCode => runtimeType.hashCode;

  @override
  String toString() {
    return 'TxActionDto()';
  }
}

/// @nodoc
class $TxActionDtoCopyWith<$Res> {
  $TxActionDtoCopyWith(TxActionDto _, $Res Function(TxActionDto) __);
}

/// Adds pattern-matching-related methods to [TxActionDto].
extension TxActionDtoPatterns on TxActionDto {
  /// A variant of `map` that fallback to returning `orElse`.
  ///
  /// It is equivalent to doing:
  /// ```dart
  /// switch (sealedClass) {
  ///   case final Subclass value:
  ///     return ...;
  ///   case _:
  ///     return orElse();
  /// }
  /// ```

  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(TxActionDto_Call value)? call,
    TResult Function(TxActionDto_Deploy value)? deploy,
    TResult Function(TxActionDto_Maintain value)? maintain,
    required TResult orElse(),
  }) {
    final _that = this;
    switch (_that) {
      case TxActionDto_Call() when call != null:
        return call(_that);
      case TxActionDto_Deploy() when deploy != null:
        return deploy(_that);
      case TxActionDto_Maintain() when maintain != null:
        return maintain(_that);
      case _:
        return orElse();
    }
  }

  /// A `switch`-like method, using callbacks.
  ///
  /// Callbacks receives the raw object, upcasted.
  /// It is equivalent to doing:
  /// ```dart
  /// switch (sealedClass) {
  ///   case final Subclass value:
  ///     return ...;
  ///   case final Subclass2 value:
  ///     return ...;
  /// }
  /// ```

  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(TxActionDto_Call value) call,
    required TResult Function(TxActionDto_Deploy value) deploy,
    required TResult Function(TxActionDto_Maintain value) maintain,
  }) {
    final _that = this;
    switch (_that) {
      case TxActionDto_Call():
        return call(_that);
      case TxActionDto_Deploy():
        return deploy(_that);
      case TxActionDto_Maintain():
        return maintain(_that);
    }
  }

  /// A variant of `map` that fallback to returning `null`.
  ///
  /// It is equivalent to doing:
  /// ```dart
  /// switch (sealedClass) {
  ///   case final Subclass value:
  ///     return ...;
  ///   case _:
  ///     return null;
  /// }
  /// ```

  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(TxActionDto_Call value)? call,
    TResult? Function(TxActionDto_Deploy value)? deploy,
    TResult? Function(TxActionDto_Maintain value)? maintain,
  }) {
    final _that = this;
    switch (_that) {
      case TxActionDto_Call() when call != null:
        return call(_that);
      case TxActionDto_Deploy() when deploy != null:
        return deploy(_that);
      case TxActionDto_Maintain() when maintain != null:
        return maintain(_that);
      case _:
        return null;
    }
  }

  /// A variant of `when` that fallback to an `orElse` callback.
  ///
  /// It is equivalent to doing:
  /// ```dart
  /// switch (sealedClass) {
  ///   case Subclass(:final field):
  ///     return ...;
  ///   case _:
  ///     return orElse();
  /// }
  /// ```

  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String addressHex, String? entryPoint)? call,
    TResult Function()? deploy,
    TResult Function()? maintain,
    required TResult orElse(),
  }) {
    final _that = this;
    switch (_that) {
      case TxActionDto_Call() when call != null:
        return call(_that.addressHex, _that.entryPoint);
      case TxActionDto_Deploy() when deploy != null:
        return deploy();
      case TxActionDto_Maintain() when maintain != null:
        return maintain();
      case _:
        return orElse();
    }
  }

  /// A `switch`-like method, using callbacks.
  ///
  /// As opposed to `map`, this offers destructuring.
  /// It is equivalent to doing:
  /// ```dart
  /// switch (sealedClass) {
  ///   case Subclass(:final field):
  ///     return ...;
  ///   case Subclass2(:final field2):
  ///     return ...;
  /// }
  /// ```

  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String addressHex, String? entryPoint) call,
    required TResult Function() deploy,
    required TResult Function() maintain,
  }) {
    final _that = this;
    switch (_that) {
      case TxActionDto_Call():
        return call(_that.addressHex, _that.entryPoint);
      case TxActionDto_Deploy():
        return deploy();
      case TxActionDto_Maintain():
        return maintain();
    }
  }

  /// A variant of `when` that fallback to returning `null`
  ///
  /// It is equivalent to doing:
  /// ```dart
  /// switch (sealedClass) {
  ///   case Subclass(:final field):
  ///     return ...;
  ///   case _:
  ///     return null;
  /// }
  /// ```

  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String addressHex, String? entryPoint)? call,
    TResult? Function()? deploy,
    TResult? Function()? maintain,
  }) {
    final _that = this;
    switch (_that) {
      case TxActionDto_Call() when call != null:
        return call(_that.addressHex, _that.entryPoint);
      case TxActionDto_Deploy() when deploy != null:
        return deploy();
      case TxActionDto_Maintain() when maintain != null:
        return maintain();
      case _:
        return null;
    }
  }
}

/// @nodoc

class TxActionDto_Call extends TxActionDto {
  const TxActionDto_Call({required this.addressHex, this.entryPoint})
      : super._();

  final String addressHex;
  final String? entryPoint;

  /// Create a copy of TxActionDto
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @pragma('vm:prefer-inline')
  $TxActionDto_CallCopyWith<TxActionDto_Call> get copyWith =>
      _$TxActionDto_CallCopyWithImpl<TxActionDto_Call>(this, _$identity);

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is TxActionDto_Call &&
            (identical(other.addressHex, addressHex) ||
                other.addressHex == addressHex) &&
            (identical(other.entryPoint, entryPoint) ||
                other.entryPoint == entryPoint));
  }

  @override
  int get hashCode => Object.hash(runtimeType, addressHex, entryPoint);

  @override
  String toString() {
    return 'TxActionDto.call(addressHex: $addressHex, entryPoint: $entryPoint)';
  }
}

/// @nodoc
abstract mixin class $TxActionDto_CallCopyWith<$Res>
    implements $TxActionDtoCopyWith<$Res> {
  factory $TxActionDto_CallCopyWith(
          TxActionDto_Call value, $Res Function(TxActionDto_Call) _then) =
      _$TxActionDto_CallCopyWithImpl;
  @useResult
  $Res call({String addressHex, String? entryPoint});
}

/// @nodoc
class _$TxActionDto_CallCopyWithImpl<$Res>
    implements $TxActionDto_CallCopyWith<$Res> {
  _$TxActionDto_CallCopyWithImpl(this._self, this._then);

  final TxActionDto_Call _self;
  final $Res Function(TxActionDto_Call) _then;

  /// Create a copy of TxActionDto
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  $Res call({
    Object? addressHex = null,
    Object? entryPoint = freezed,
  }) {
    return _then(TxActionDto_Call(
      addressHex: null == addressHex
          ? _self.addressHex
          : addressHex // ignore: cast_nullable_to_non_nullable
              as String,
      entryPoint: freezed == entryPoint
          ? _self.entryPoint
          : entryPoint // ignore: cast_nullable_to_non_nullable
              as String?,
    ));
  }
}

/// @nodoc

class TxActionDto_Deploy extends TxActionDto {
  const TxActionDto_Deploy() : super._();

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType && other is TxActionDto_Deploy);
  }

  @override
  int get hashCode => runtimeType.hashCode;

  @override
  String toString() {
    return 'TxActionDto.deploy()';
  }
}

/// @nodoc

class TxActionDto_Maintain extends TxActionDto {
  const TxActionDto_Maintain() : super._();

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType && other is TxActionDto_Maintain);
  }

  @override
  int get hashCode => runtimeType.hashCode;

  @override
  String toString() {
    return 'TxActionDto.maintain()';
  }
}

// dart format on
