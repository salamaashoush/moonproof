// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'chain.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// dart format off
T _$identity<T>(T value) => value;

/// @nodoc
mixin _$HolderRef {
  String get address;

  /// Create a copy of HolderRef
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @pragma('vm:prefer-inline')
  $HolderRefCopyWith<HolderRef> get copyWith =>
      _$HolderRefCopyWithImpl<HolderRef>(this as HolderRef, _$identity);

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is HolderRef &&
            (identical(other.address, address) || other.address == address));
  }

  @override
  int get hashCode => Object.hash(runtimeType, address);

  @override
  String toString() {
    return 'HolderRef(address: $address)';
  }
}

/// @nodoc
abstract mixin class $HolderRefCopyWith<$Res> {
  factory $HolderRefCopyWith(HolderRef value, $Res Function(HolderRef) _then) =
      _$HolderRefCopyWithImpl;
  @useResult
  $Res call({String address});
}

/// @nodoc
class _$HolderRefCopyWithImpl<$Res> implements $HolderRefCopyWith<$Res> {
  _$HolderRefCopyWithImpl(this._self, this._then);

  final HolderRef _self;
  final $Res Function(HolderRef) _then;

  /// Create a copy of HolderRef
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({
    Object? address = null,
  }) {
    return _then(_self.copyWith(
      address: null == address
          ? _self.address
          : address // ignore: cast_nullable_to_non_nullable
              as String,
    ));
  }
}

/// Adds pattern-matching-related methods to [HolderRef].
extension HolderRefPatterns on HolderRef {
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
    TResult Function(HolderRef_User value)? user,
    TResult Function(HolderRef_Contract value)? contract,
    required TResult orElse(),
  }) {
    final _that = this;
    switch (_that) {
      case HolderRef_User() when user != null:
        return user(_that);
      case HolderRef_Contract() when contract != null:
        return contract(_that);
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
    required TResult Function(HolderRef_User value) user,
    required TResult Function(HolderRef_Contract value) contract,
  }) {
    final _that = this;
    switch (_that) {
      case HolderRef_User():
        return user(_that);
      case HolderRef_Contract():
        return contract(_that);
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
    TResult? Function(HolderRef_User value)? user,
    TResult? Function(HolderRef_Contract value)? contract,
  }) {
    final _that = this;
    switch (_that) {
      case HolderRef_User() when user != null:
        return user(_that);
      case HolderRef_Contract() when contract != null:
        return contract(_that);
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
    TResult Function(String address)? user,
    TResult Function(String address)? contract,
    required TResult orElse(),
  }) {
    final _that = this;
    switch (_that) {
      case HolderRef_User() when user != null:
        return user(_that.address);
      case HolderRef_Contract() when contract != null:
        return contract(_that.address);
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
    required TResult Function(String address) user,
    required TResult Function(String address) contract,
  }) {
    final _that = this;
    switch (_that) {
      case HolderRef_User():
        return user(_that.address);
      case HolderRef_Contract():
        return contract(_that.address);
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
    TResult? Function(String address)? user,
    TResult? Function(String address)? contract,
  }) {
    final _that = this;
    switch (_that) {
      case HolderRef_User() when user != null:
        return user(_that.address);
      case HolderRef_Contract() when contract != null:
        return contract(_that.address);
      case _:
        return null;
    }
  }
}

/// @nodoc

class HolderRef_User extends HolderRef {
  const HolderRef_User({required this.address}) : super._();

  @override
  final String address;

  /// Create a copy of HolderRef
  /// with the given fields replaced by the non-null parameter values.
  @override
  @JsonKey(includeFromJson: false, includeToJson: false)
  @pragma('vm:prefer-inline')
  $HolderRef_UserCopyWith<HolderRef_User> get copyWith =>
      _$HolderRef_UserCopyWithImpl<HolderRef_User>(this, _$identity);

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is HolderRef_User &&
            (identical(other.address, address) || other.address == address));
  }

  @override
  int get hashCode => Object.hash(runtimeType, address);

  @override
  String toString() {
    return 'HolderRef.user(address: $address)';
  }
}

/// @nodoc
abstract mixin class $HolderRef_UserCopyWith<$Res>
    implements $HolderRefCopyWith<$Res> {
  factory $HolderRef_UserCopyWith(
          HolderRef_User value, $Res Function(HolderRef_User) _then) =
      _$HolderRef_UserCopyWithImpl;
  @override
  @useResult
  $Res call({String address});
}

/// @nodoc
class _$HolderRef_UserCopyWithImpl<$Res>
    implements $HolderRef_UserCopyWith<$Res> {
  _$HolderRef_UserCopyWithImpl(this._self, this._then);

  final HolderRef_User _self;
  final $Res Function(HolderRef_User) _then;

  /// Create a copy of HolderRef
  /// with the given fields replaced by the non-null parameter values.
  @override
  @pragma('vm:prefer-inline')
  $Res call({
    Object? address = null,
  }) {
    return _then(HolderRef_User(
      address: null == address
          ? _self.address
          : address // ignore: cast_nullable_to_non_nullable
              as String,
    ));
  }
}

/// @nodoc

class HolderRef_Contract extends HolderRef {
  const HolderRef_Contract({required this.address}) : super._();

  @override
  final String address;

  /// Create a copy of HolderRef
  /// with the given fields replaced by the non-null parameter values.
  @override
  @JsonKey(includeFromJson: false, includeToJson: false)
  @pragma('vm:prefer-inline')
  $HolderRef_ContractCopyWith<HolderRef_Contract> get copyWith =>
      _$HolderRef_ContractCopyWithImpl<HolderRef_Contract>(this, _$identity);

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is HolderRef_Contract &&
            (identical(other.address, address) || other.address == address));
  }

  @override
  int get hashCode => Object.hash(runtimeType, address);

  @override
  String toString() {
    return 'HolderRef.contract(address: $address)';
  }
}

/// @nodoc
abstract mixin class $HolderRef_ContractCopyWith<$Res>
    implements $HolderRefCopyWith<$Res> {
  factory $HolderRef_ContractCopyWith(
          HolderRef_Contract value, $Res Function(HolderRef_Contract) _then) =
      _$HolderRef_ContractCopyWithImpl;
  @override
  @useResult
  $Res call({String address});
}

/// @nodoc
class _$HolderRef_ContractCopyWithImpl<$Res>
    implements $HolderRef_ContractCopyWith<$Res> {
  _$HolderRef_ContractCopyWithImpl(this._self, this._then);

  final HolderRef_Contract _self;
  final $Res Function(HolderRef_Contract) _then;

  /// Create a copy of HolderRef
  /// with the given fields replaced by the non-null parameter values.
  @override
  @pragma('vm:prefer-inline')
  $Res call({
    Object? address = null,
  }) {
    return _then(HolderRef_Contract(
      address: null == address
          ? _self.address
          : address // ignore: cast_nullable_to_non_nullable
              as String,
    ));
  }
}

/// @nodoc
mixin _$RuntimeValue {
  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType && other is RuntimeValue);
  }

  @override
  int get hashCode => runtimeType.hashCode;

  @override
  String toString() {
    return 'RuntimeValue()';
  }
}

/// @nodoc
class $RuntimeValueCopyWith<$Res> {
  $RuntimeValueCopyWith(RuntimeValue _, $Res Function(RuntimeValue) __);
}

/// Adds pattern-matching-related methods to [RuntimeValue].
extension RuntimeValuePatterns on RuntimeValue {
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
    TResult Function(RuntimeValue_Null value)? null_,
    TResult Function(RuntimeValue_Bool value)? bool,
    TResult Function(RuntimeValue_Int value)? int,
    TResult Function(RuntimeValue_Bytes value)? bytes,
    TResult Function(RuntimeValue_Str value)? str,
    TResult Function(RuntimeValue_Array value)? array,
    TResult Function(RuntimeValue_Object value)? object,
    required TResult orElse(),
  }) {
    final _that = this;
    switch (_that) {
      case RuntimeValue_Null() when null_ != null:
        return null_(_that);
      case RuntimeValue_Bool() when bool != null:
        return bool(_that);
      case RuntimeValue_Int() when int != null:
        return int(_that);
      case RuntimeValue_Bytes() when bytes != null:
        return bytes(_that);
      case RuntimeValue_Str() when str != null:
        return str(_that);
      case RuntimeValue_Array() when array != null:
        return array(_that);
      case RuntimeValue_Object() when object != null:
        return object(_that);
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
    required TResult Function(RuntimeValue_Null value) null_,
    required TResult Function(RuntimeValue_Bool value) bool,
    required TResult Function(RuntimeValue_Int value) int,
    required TResult Function(RuntimeValue_Bytes value) bytes,
    required TResult Function(RuntimeValue_Str value) str,
    required TResult Function(RuntimeValue_Array value) array,
    required TResult Function(RuntimeValue_Object value) object,
  }) {
    final _that = this;
    switch (_that) {
      case RuntimeValue_Null():
        return null_(_that);
      case RuntimeValue_Bool():
        return bool(_that);
      case RuntimeValue_Int():
        return int(_that);
      case RuntimeValue_Bytes():
        return bytes(_that);
      case RuntimeValue_Str():
        return str(_that);
      case RuntimeValue_Array():
        return array(_that);
      case RuntimeValue_Object():
        return object(_that);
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
    TResult? Function(RuntimeValue_Null value)? null_,
    TResult? Function(RuntimeValue_Bool value)? bool,
    TResult? Function(RuntimeValue_Int value)? int,
    TResult? Function(RuntimeValue_Bytes value)? bytes,
    TResult? Function(RuntimeValue_Str value)? str,
    TResult? Function(RuntimeValue_Array value)? array,
    TResult? Function(RuntimeValue_Object value)? object,
  }) {
    final _that = this;
    switch (_that) {
      case RuntimeValue_Null() when null_ != null:
        return null_(_that);
      case RuntimeValue_Bool() when bool != null:
        return bool(_that);
      case RuntimeValue_Int() when int != null:
        return int(_that);
      case RuntimeValue_Bytes() when bytes != null:
        return bytes(_that);
      case RuntimeValue_Str() when str != null:
        return str(_that);
      case RuntimeValue_Array() when array != null:
        return array(_that);
      case RuntimeValue_Object() when object != null:
        return object(_that);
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
    TResult Function()? null_,
    TResult Function(bool value)? bool,
    TResult Function(String value)? int,
    TResult Function(Uint8List value)? bytes,
    TResult Function(String value)? str,
    TResult Function(List<RuntimeValue> items)? array,
    TResult Function(List<RuntimeValueEntry> entries)? object,
    required TResult orElse(),
  }) {
    final _that = this;
    switch (_that) {
      case RuntimeValue_Null() when null_ != null:
        return null_();
      case RuntimeValue_Bool() when bool != null:
        return bool(_that.value);
      case RuntimeValue_Int() when int != null:
        return int(_that.value);
      case RuntimeValue_Bytes() when bytes != null:
        return bytes(_that.value);
      case RuntimeValue_Str() when str != null:
        return str(_that.value);
      case RuntimeValue_Array() when array != null:
        return array(_that.items);
      case RuntimeValue_Object() when object != null:
        return object(_that.entries);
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
    required TResult Function() null_,
    required TResult Function(bool value) bool,
    required TResult Function(String value) int,
    required TResult Function(Uint8List value) bytes,
    required TResult Function(String value) str,
    required TResult Function(List<RuntimeValue> items) array,
    required TResult Function(List<RuntimeValueEntry> entries) object,
  }) {
    final _that = this;
    switch (_that) {
      case RuntimeValue_Null():
        return null_();
      case RuntimeValue_Bool():
        return bool(_that.value);
      case RuntimeValue_Int():
        return int(_that.value);
      case RuntimeValue_Bytes():
        return bytes(_that.value);
      case RuntimeValue_Str():
        return str(_that.value);
      case RuntimeValue_Array():
        return array(_that.items);
      case RuntimeValue_Object():
        return object(_that.entries);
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
    TResult? Function()? null_,
    TResult? Function(bool value)? bool,
    TResult? Function(String value)? int,
    TResult? Function(Uint8List value)? bytes,
    TResult? Function(String value)? str,
    TResult? Function(List<RuntimeValue> items)? array,
    TResult? Function(List<RuntimeValueEntry> entries)? object,
  }) {
    final _that = this;
    switch (_that) {
      case RuntimeValue_Null() when null_ != null:
        return null_();
      case RuntimeValue_Bool() when bool != null:
        return bool(_that.value);
      case RuntimeValue_Int() when int != null:
        return int(_that.value);
      case RuntimeValue_Bytes() when bytes != null:
        return bytes(_that.value);
      case RuntimeValue_Str() when str != null:
        return str(_that.value);
      case RuntimeValue_Array() when array != null:
        return array(_that.items);
      case RuntimeValue_Object() when object != null:
        return object(_that.entries);
      case _:
        return null;
    }
  }
}

/// @nodoc

class RuntimeValue_Null extends RuntimeValue {
  const RuntimeValue_Null() : super._();

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType && other is RuntimeValue_Null);
  }

  @override
  int get hashCode => runtimeType.hashCode;

  @override
  String toString() {
    return 'RuntimeValue.null_()';
  }
}

/// @nodoc

class RuntimeValue_Bool extends RuntimeValue {
  const RuntimeValue_Bool({required this.value}) : super._();

  final bool value;

  /// Create a copy of RuntimeValue
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @pragma('vm:prefer-inline')
  $RuntimeValue_BoolCopyWith<RuntimeValue_Bool> get copyWith =>
      _$RuntimeValue_BoolCopyWithImpl<RuntimeValue_Bool>(this, _$identity);

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is RuntimeValue_Bool &&
            (identical(other.value, value) || other.value == value));
  }

  @override
  int get hashCode => Object.hash(runtimeType, value);

  @override
  String toString() {
    return 'RuntimeValue.bool(value: $value)';
  }
}

/// @nodoc
abstract mixin class $RuntimeValue_BoolCopyWith<$Res>
    implements $RuntimeValueCopyWith<$Res> {
  factory $RuntimeValue_BoolCopyWith(
          RuntimeValue_Bool value, $Res Function(RuntimeValue_Bool) _then) =
      _$RuntimeValue_BoolCopyWithImpl;
  @useResult
  $Res call({bool value});
}

/// @nodoc
class _$RuntimeValue_BoolCopyWithImpl<$Res>
    implements $RuntimeValue_BoolCopyWith<$Res> {
  _$RuntimeValue_BoolCopyWithImpl(this._self, this._then);

  final RuntimeValue_Bool _self;
  final $Res Function(RuntimeValue_Bool) _then;

  /// Create a copy of RuntimeValue
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  $Res call({
    Object? value = null,
  }) {
    return _then(RuntimeValue_Bool(
      value: null == value
          ? _self.value
          : value // ignore: cast_nullable_to_non_nullable
              as bool,
    ));
  }
}

/// @nodoc

class RuntimeValue_Int extends RuntimeValue {
  const RuntimeValue_Int({required this.value}) : super._();

  final String value;

  /// Create a copy of RuntimeValue
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @pragma('vm:prefer-inline')
  $RuntimeValue_IntCopyWith<RuntimeValue_Int> get copyWith =>
      _$RuntimeValue_IntCopyWithImpl<RuntimeValue_Int>(this, _$identity);

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is RuntimeValue_Int &&
            (identical(other.value, value) || other.value == value));
  }

  @override
  int get hashCode => Object.hash(runtimeType, value);

  @override
  String toString() {
    return 'RuntimeValue.int(value: $value)';
  }
}

/// @nodoc
abstract mixin class $RuntimeValue_IntCopyWith<$Res>
    implements $RuntimeValueCopyWith<$Res> {
  factory $RuntimeValue_IntCopyWith(
          RuntimeValue_Int value, $Res Function(RuntimeValue_Int) _then) =
      _$RuntimeValue_IntCopyWithImpl;
  @useResult
  $Res call({String value});
}

/// @nodoc
class _$RuntimeValue_IntCopyWithImpl<$Res>
    implements $RuntimeValue_IntCopyWith<$Res> {
  _$RuntimeValue_IntCopyWithImpl(this._self, this._then);

  final RuntimeValue_Int _self;
  final $Res Function(RuntimeValue_Int) _then;

  /// Create a copy of RuntimeValue
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  $Res call({
    Object? value = null,
  }) {
    return _then(RuntimeValue_Int(
      value: null == value
          ? _self.value
          : value // ignore: cast_nullable_to_non_nullable
              as String,
    ));
  }
}

/// @nodoc

class RuntimeValue_Bytes extends RuntimeValue {
  const RuntimeValue_Bytes({required this.value}) : super._();

  final Uint8List value;

  /// Create a copy of RuntimeValue
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @pragma('vm:prefer-inline')
  $RuntimeValue_BytesCopyWith<RuntimeValue_Bytes> get copyWith =>
      _$RuntimeValue_BytesCopyWithImpl<RuntimeValue_Bytes>(this, _$identity);

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is RuntimeValue_Bytes &&
            const DeepCollectionEquality().equals(other.value, value));
  }

  @override
  int get hashCode =>
      Object.hash(runtimeType, const DeepCollectionEquality().hash(value));

  @override
  String toString() {
    return 'RuntimeValue.bytes(value: $value)';
  }
}

/// @nodoc
abstract mixin class $RuntimeValue_BytesCopyWith<$Res>
    implements $RuntimeValueCopyWith<$Res> {
  factory $RuntimeValue_BytesCopyWith(
          RuntimeValue_Bytes value, $Res Function(RuntimeValue_Bytes) _then) =
      _$RuntimeValue_BytesCopyWithImpl;
  @useResult
  $Res call({Uint8List value});
}

/// @nodoc
class _$RuntimeValue_BytesCopyWithImpl<$Res>
    implements $RuntimeValue_BytesCopyWith<$Res> {
  _$RuntimeValue_BytesCopyWithImpl(this._self, this._then);

  final RuntimeValue_Bytes _self;
  final $Res Function(RuntimeValue_Bytes) _then;

  /// Create a copy of RuntimeValue
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  $Res call({
    Object? value = null,
  }) {
    return _then(RuntimeValue_Bytes(
      value: null == value
          ? _self.value
          : value // ignore: cast_nullable_to_non_nullable
              as Uint8List,
    ));
  }
}

/// @nodoc

class RuntimeValue_Str extends RuntimeValue {
  const RuntimeValue_Str({required this.value}) : super._();

  final String value;

  /// Create a copy of RuntimeValue
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @pragma('vm:prefer-inline')
  $RuntimeValue_StrCopyWith<RuntimeValue_Str> get copyWith =>
      _$RuntimeValue_StrCopyWithImpl<RuntimeValue_Str>(this, _$identity);

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is RuntimeValue_Str &&
            (identical(other.value, value) || other.value == value));
  }

  @override
  int get hashCode => Object.hash(runtimeType, value);

  @override
  String toString() {
    return 'RuntimeValue.str(value: $value)';
  }
}

/// @nodoc
abstract mixin class $RuntimeValue_StrCopyWith<$Res>
    implements $RuntimeValueCopyWith<$Res> {
  factory $RuntimeValue_StrCopyWith(
          RuntimeValue_Str value, $Res Function(RuntimeValue_Str) _then) =
      _$RuntimeValue_StrCopyWithImpl;
  @useResult
  $Res call({String value});
}

/// @nodoc
class _$RuntimeValue_StrCopyWithImpl<$Res>
    implements $RuntimeValue_StrCopyWith<$Res> {
  _$RuntimeValue_StrCopyWithImpl(this._self, this._then);

  final RuntimeValue_Str _self;
  final $Res Function(RuntimeValue_Str) _then;

  /// Create a copy of RuntimeValue
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  $Res call({
    Object? value = null,
  }) {
    return _then(RuntimeValue_Str(
      value: null == value
          ? _self.value
          : value // ignore: cast_nullable_to_non_nullable
              as String,
    ));
  }
}

/// @nodoc

class RuntimeValue_Array extends RuntimeValue {
  const RuntimeValue_Array({required final List<RuntimeValue> items})
      : _items = items,
        super._();

  final List<RuntimeValue> _items;
  List<RuntimeValue> get items {
    if (_items is EqualUnmodifiableListView) return _items;
    // ignore: implicit_dynamic_type
    return EqualUnmodifiableListView(_items);
  }

  /// Create a copy of RuntimeValue
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @pragma('vm:prefer-inline')
  $RuntimeValue_ArrayCopyWith<RuntimeValue_Array> get copyWith =>
      _$RuntimeValue_ArrayCopyWithImpl<RuntimeValue_Array>(this, _$identity);

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is RuntimeValue_Array &&
            const DeepCollectionEquality().equals(other._items, _items));
  }

  @override
  int get hashCode =>
      Object.hash(runtimeType, const DeepCollectionEquality().hash(_items));

  @override
  String toString() {
    return 'RuntimeValue.array(items: $items)';
  }
}

/// @nodoc
abstract mixin class $RuntimeValue_ArrayCopyWith<$Res>
    implements $RuntimeValueCopyWith<$Res> {
  factory $RuntimeValue_ArrayCopyWith(
          RuntimeValue_Array value, $Res Function(RuntimeValue_Array) _then) =
      _$RuntimeValue_ArrayCopyWithImpl;
  @useResult
  $Res call({List<RuntimeValue> items});
}

/// @nodoc
class _$RuntimeValue_ArrayCopyWithImpl<$Res>
    implements $RuntimeValue_ArrayCopyWith<$Res> {
  _$RuntimeValue_ArrayCopyWithImpl(this._self, this._then);

  final RuntimeValue_Array _self;
  final $Res Function(RuntimeValue_Array) _then;

  /// Create a copy of RuntimeValue
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  $Res call({
    Object? items = null,
  }) {
    return _then(RuntimeValue_Array(
      items: null == items
          ? _self._items
          : items // ignore: cast_nullable_to_non_nullable
              as List<RuntimeValue>,
    ));
  }
}

/// @nodoc

class RuntimeValue_Object extends RuntimeValue {
  const RuntimeValue_Object({required final List<RuntimeValueEntry> entries})
      : _entries = entries,
        super._();

  final List<RuntimeValueEntry> _entries;
  List<RuntimeValueEntry> get entries {
    if (_entries is EqualUnmodifiableListView) return _entries;
    // ignore: implicit_dynamic_type
    return EqualUnmodifiableListView(_entries);
  }

  /// Create a copy of RuntimeValue
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @pragma('vm:prefer-inline')
  $RuntimeValue_ObjectCopyWith<RuntimeValue_Object> get copyWith =>
      _$RuntimeValue_ObjectCopyWithImpl<RuntimeValue_Object>(this, _$identity);

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is RuntimeValue_Object &&
            const DeepCollectionEquality().equals(other._entries, _entries));
  }

  @override
  int get hashCode =>
      Object.hash(runtimeType, const DeepCollectionEquality().hash(_entries));

  @override
  String toString() {
    return 'RuntimeValue.object(entries: $entries)';
  }
}

/// @nodoc
abstract mixin class $RuntimeValue_ObjectCopyWith<$Res>
    implements $RuntimeValueCopyWith<$Res> {
  factory $RuntimeValue_ObjectCopyWith(
          RuntimeValue_Object value, $Res Function(RuntimeValue_Object) _then) =
      _$RuntimeValue_ObjectCopyWithImpl;
  @useResult
  $Res call({List<RuntimeValueEntry> entries});
}

/// @nodoc
class _$RuntimeValue_ObjectCopyWithImpl<$Res>
    implements $RuntimeValue_ObjectCopyWith<$Res> {
  _$RuntimeValue_ObjectCopyWithImpl(this._self, this._then);

  final RuntimeValue_Object _self;
  final $Res Function(RuntimeValue_Object) _then;

  /// Create a copy of RuntimeValue
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  $Res call({
    Object? entries = null,
  }) {
    return _then(RuntimeValue_Object(
      entries: null == entries
          ? _self._entries
          : entries // ignore: cast_nullable_to_non_nullable
              as List<RuntimeValueEntry>,
    ));
  }
}

// dart format on
