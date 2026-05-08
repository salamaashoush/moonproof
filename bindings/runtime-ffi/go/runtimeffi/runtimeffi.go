
package runtimeffi

// #include <runtimeffi.h>
import "C"

import (
	"bytes"
	"fmt"
	"io"
	"unsafe"
	"encoding/binary"
	"reflect"
	"runtime/cgo"
	"errors"
	"math"
	"runtime"
	"sync"
	"sync/atomic"
)



// This is needed, because as of go 1.24
// type RustBuffer C.RustBuffer cannot have methods,
// RustBuffer is treated as non-local type
type GoRustBuffer struct {
	inner C.RustBuffer
}

type RustBufferI interface {
	AsReader() *bytes.Reader
	Free()
	ToGoBytes() []byte
	Data() unsafe.Pointer
	Len() uint64
	Capacity() uint64
}

// C.RustBuffer fields exposed as an interface so they can be accessed in different Go packages.
// See https://github.com/golang/go/issues/13467
type ExternalCRustBuffer interface {
	Data() unsafe.Pointer
	Len() uint64
	Capacity() uint64
}

func RustBufferFromC(b C.RustBuffer) ExternalCRustBuffer {
	return GoRustBuffer {
		inner: b,
	}
}

func CFromRustBuffer(b ExternalCRustBuffer) C.RustBuffer {
	return C.RustBuffer {
		capacity: C.uint64_t(b.Capacity()),
		len: C.uint64_t(b.Len()),
		data: (*C.uchar)(b.Data()),
	}
}

func RustBufferFromExternal(b ExternalCRustBuffer) GoRustBuffer {
	return GoRustBuffer {
		inner: C.RustBuffer {
			capacity: C.uint64_t(b.Capacity()),
			len: C.uint64_t(b.Len()),
			data: (*C.uchar)(b.Data()),
		},
	}
}

func (cb GoRustBuffer) Capacity() uint64 {
	return uint64(cb.inner.capacity)
}

func (cb GoRustBuffer) Len() uint64 {
	return uint64(cb.inner.len)
}

func (cb GoRustBuffer) Data() unsafe.Pointer {
	return unsafe.Pointer(cb.inner.data)
}

func (cb GoRustBuffer) AsReader() *bytes.Reader {
	b := unsafe.Slice((*byte)(cb.inner.data), C.uint64_t(cb.inner.len))
	return bytes.NewReader(b)
}

func (cb GoRustBuffer) Free() {
	rustCall(func( status *C.RustCallStatus) bool {
		C.ffi_moonproof_runtime_ffi_rustbuffer_free(cb.inner, status)
		return false
	})
}

func (cb GoRustBuffer) ToGoBytes() []byte {
	return C.GoBytes(unsafe.Pointer(cb.inner.data), C.int(cb.inner.len))
}


func stringToRustBuffer(str string) C.RustBuffer {
	return bytesToRustBuffer([]byte(str))
}

func bytesToRustBuffer(b []byte) C.RustBuffer {
	if len(b) == 0 {
		return C.RustBuffer{}
	}
	// We can pass the pointer along here, as it is pinned
	// for the duration of this call
	foreign := C.ForeignBytes {
		len: C.int(len(b)),
		data: (*C.uchar)(unsafe.Pointer(&b[0])),
	}
	
	return rustCall(func( status *C.RustCallStatus) C.RustBuffer {
		return C.ffi_moonproof_runtime_ffi_rustbuffer_from_bytes(foreign, status)
	})
}


type BufLifter[GoType any] interface {
	Lift(value RustBufferI) GoType
}

type BufLowerer[GoType any] interface {
	Lower(value GoType) C.RustBuffer
}

type BufReader[GoType any] interface {
	Read(reader io.Reader) GoType
}

type BufWriter[GoType any] interface {
	Write(writer io.Writer, value GoType)
}

func LowerIntoRustBuffer[GoType any](bufWriter BufWriter[GoType], value GoType) C.RustBuffer {
	// This might be not the most efficient way but it does not require knowing allocation size
	// beforehand
	var buffer bytes.Buffer
	bufWriter.Write(&buffer, value)

	bytes, err := io.ReadAll(&buffer)
	if err != nil {
		panic(fmt.Errorf("reading written data: %w", err))
	}
	return bytesToRustBuffer(bytes)
}

func LiftFromRustBuffer[GoType any](bufReader BufReader[GoType], rbuf RustBufferI) GoType {
	defer rbuf.Free()
	reader := rbuf.AsReader()
	item := bufReader.Read(reader)
	if reader.Len() > 0 {
		// TODO: Remove this
		leftover, _ := io.ReadAll(reader)
		panic(fmt.Errorf("Junk remaining in buffer after lifting: %s", string(leftover)))
	}
	return item
}



func rustCallWithError[E any, U any](converter BufReader[E], callback func(*C.RustCallStatus) U) (U, E) {
	var status C.RustCallStatus
	returnValue := callback(&status)
	err := checkCallStatus(converter, status)
	return returnValue, err
}

func checkCallStatus[E any](converter BufReader[E], status C.RustCallStatus) E {
	switch status.code {
	case 0:
		var zero E
		return zero
	case 1:
		return LiftFromRustBuffer(converter, GoRustBuffer { inner: status.errorBuf })
	case 2:
		// when the rust code sees a panic, it tries to construct a rustBuffer
		// with the message.  but if that code panics, then it just sends back
		// an empty buffer.
		if status.errorBuf.len > 0 {
			panic(fmt.Errorf("%s", FfiConverterStringINSTANCE.Lift(GoRustBuffer { inner: status.errorBuf })))
		} else {
			panic(fmt.Errorf("Rust panicked while handling Rust panic"))
		}
	default:
		panic(fmt.Errorf("unknown status code: %d", status.code))
	}
}

func checkCallStatusUnknown(status C.RustCallStatus) error {
	switch status.code {
	case 0:
		return nil
	case 1:
		panic(fmt.Errorf("function not returning an error returned an error"))
	case 2:
		// when the rust code sees a panic, it tries to construct a C.RustBuffer
		// with the message.  but if that code panics, then it just sends back
		// an empty buffer.
		if status.errorBuf.len > 0 {
			panic(fmt.Errorf("%s", FfiConverterStringINSTANCE.Lift(GoRustBuffer {
				inner: status.errorBuf,
			})))
		} else {
			panic(fmt.Errorf("Rust panicked while handling Rust panic"))
		}
	default:
		return fmt.Errorf("unknown status code: %d", status.code)
	}
}

func rustCall[U any](callback func(*C.RustCallStatus) U) U {
	returnValue, err := rustCallWithError[error](nil, callback)
	if err != nil {
		panic(err)
	}
	return returnValue
}

type NativeError interface {
	AsError() error
}


func writeInt8(writer io.Writer, value int8) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeUint8(writer io.Writer, value uint8) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeInt16(writer io.Writer, value int16) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeUint16(writer io.Writer, value uint16) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeInt32(writer io.Writer, value int32) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeUint32(writer io.Writer, value uint32) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeInt64(writer io.Writer, value int64) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeUint64(writer io.Writer, value uint64) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeFloat32(writer io.Writer, value float32) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeFloat64(writer io.Writer, value float64) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}


func readInt8(reader io.Reader) int8 {
	var result int8
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readUint8(reader io.Reader) uint8 {
	var result uint8
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readInt16(reader io.Reader) int16 {
	var result int16
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readUint16(reader io.Reader) uint16 {
	var result uint16
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readInt32(reader io.Reader) int32 {
	var result int32
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readUint32(reader io.Reader) uint32 {
	var result uint32
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readInt64(reader io.Reader) int64 {
	var result int64
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readUint64(reader io.Reader) uint64 {
	var result uint64
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readFloat32(reader io.Reader) float32 {
	var result float32
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readFloat64(reader io.Reader) float64 {
	var result float64
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func init() {
        
        FfiConverterWitnessesINSTANCE.register();
        uniffiCheckChecksums()
}


func uniffiCheckChecksums() {
	// Get the bindings contract version from our ComponentInterface
	bindingsContractVersion := 30
	// Get the scaffolding contract version by calling the into the dylib
	scaffoldingContractVersion := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint32_t {
		return C.ffi_moonproof_runtime_ffi_uniffi_contract_version()
	})
	if bindingsContractVersion != int(scaffoldingContractVersion) {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: UniFFI contract version mismatch")
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_moonproof_runtime_ffi_version()
	})
	if checksum != 27813 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_moonproof_runtime_ffi_version: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_ir_executable_with_verifier_keys()
	})
	if checksum != 50411 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_ir_executable_with_verifier_keys: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_field_at()
	})
	if checksum != 19412 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_field_at: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_project_atoms_as_json()
	})
	if checksum != 2575 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_project_atoms_as_json: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_type_descriptor_kind()
	})
	if checksum != 52320 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_type_descriptor_kind: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_type_descriptor_name()
	})
	if checksum != 19996 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_type_descriptor_name: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_address_to_hex()
	})
	if checksum != 38646 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_address_to_hex: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_contract_address_to_hex()
	})
	if checksum != 2661 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_contract_address_to_hex: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_decode_contract_address()
	})
	if checksum != 17730 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_decode_contract_address: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_decode_contract_state_hex()
	})
	if checksum != 51264 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_decode_contract_state_hex: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_encode_contract_state_hex()
	})
	if checksum != 16568 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_encode_contract_state_hex: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_atom_buffer_to_aligned()
	})
	if checksum != 45584 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_atom_buffer_to_aligned: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_decode_aligned_value_full()
	})
	if checksum != 6012 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_decode_aligned_value_full: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_encode_bool()
	})
	if checksum != 52950 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_encode_bool: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_encode_bytes()
	})
	if checksum != 12640 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_encode_bytes: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_encode_default()
	})
	if checksum != 31643 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_encode_default: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_encode_field()
	})
	if checksum != 17661 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_encode_field: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_encode_literal()
	})
	if checksum != 35495 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_encode_literal: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_encode_uint()
	})
	if checksum != 24795 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_encode_uint: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_json_as_u128()
	})
	if checksum != 36421 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_json_as_u128: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_walk_cell()
	})
	if checksum != 17912 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_walk_cell: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_walk_counter()
	})
	if checksum != 65103 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_walk_counter: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_walk_historic_merkle_tree()
	})
	if checksum != 14242 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_walk_historic_merkle_tree: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_walk_list()
	})
	if checksum != 10027 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_walk_list: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_walk_map()
	})
	if checksum != 55174 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_walk_map: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_walk_merkle_tree()
	})
	if checksum != 17294 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_walk_merkle_tree: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_walk_set()
	})
	if checksum != 23867 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_walk_set: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_func_empty_compact_zswap_local_state()
	})
	if checksum != 50050 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_func_empty_compact_zswap_local_state: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_project_field_as_runtime_value()
	})
	if checksum != 1193 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_project_field_as_runtime_value: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_read_cell_field()
	})
	if checksum != 46813 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_read_cell_field: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_read_counter_field()
	})
	if checksum != 7580 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_read_counter_field: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_read_historic_merkle_tree_field()
	})
	if checksum != 41166 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_read_historic_merkle_tree_field: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_read_list_field()
	})
	if checksum != 3086 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_read_list_field: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_read_map_field()
	})
	if checksum != 13112 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_read_map_field: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_read_merkle_tree_field()
	})
	if checksum != 36283 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_read_merkle_tree_field: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_read_set_field()
	})
	if checksum != 54075 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_read_set_field: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_to_bytes()
	})
	if checksum != 41729 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_to_bytes: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_to_hex()
	})
	if checksum != 28176 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractstatehandle_to_hex: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_irexecutable_circuit_names()
	})
	if checksum != 23735 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_irexecutable_circuit_names: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_irexecutable_execute_circuit()
	})
	if checksum != 53795 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_irexecutable_execute_circuit: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_irexecutable_initialize()
	})
	if checksum != 55686 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_irexecutable_initialize: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_irexecutable_ledger_field_names()
	})
	if checksum != 19867 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_irexecutable_ledger_field_names: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_irexecutable_ledger_schemas()
	})
	if checksum != 49554 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_irexecutable_ledger_schemas: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_irexecutable_provable_circuit_ids()
	})
	if checksum != 51798 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_irexecutable_provable_circuit_ids: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_irexecutable_witness_names()
	})
	if checksum != 44463 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_irexecutable_witness_names: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_as_cell_atoms()
	})
	if checksum != 51176 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_as_cell_atoms: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_as_counter_atoms()
	})
	if checksum != 9975 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_as_counter_atoms: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_as_historic_merkle_tree_snapshot()
	})
	if checksum != 4081 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_as_historic_merkle_tree_snapshot: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_as_list_entries()
	})
	if checksum != 65509 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_as_list_entries: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_as_map_entries()
	})
	if checksum != 4303 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_as_map_entries: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_as_merkle_tree_snapshot()
	})
	if checksum != 54477 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_as_merkle_tree_snapshot: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_as_set_entries()
	})
	if checksum != 45432 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_as_set_entries: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_kind()
	})
	if checksum != 25532 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_statevaluehandle_kind: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_circuit_names()
	})
	if checksum != 5074 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_circuit_names: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_circuit_signatures()
	})
	if checksum != 7745 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_circuit_signatures: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_compiler_version()
	})
	if checksum != 44020 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_compiler_version: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_constructor_arguments()
	})
	if checksum != 56034 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_constructor_arguments: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_constructor_json()
	})
	if checksum != 17818 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_constructor_json: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_contract_metadata()
	})
	if checksum != 1609 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_contract_metadata: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_descriptor_by_name()
	})
	if checksum != 1049 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_descriptor_by_name: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_descriptor_entries()
	})
	if checksum != 18558 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_descriptor_entries: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_language_version()
	})
	if checksum != 15722 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_language_version: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_ledger_field_names()
	})
	if checksum != 27149 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_ledger_field_names: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_ledger_fields()
	})
	if checksum != 49288 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_ledger_fields: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_native_names()
	})
	if checksum != 13585 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_native_names: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_native_signatures()
	})
	if checksum != 54955 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_native_signatures: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_provable_circuit_ids()
	})
	if checksum != 47446 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_provable_circuit_ids: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_runtime_version()
	})
	if checksum != 49898 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_runtime_version: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_schema_version()
	})
	if checksum != 32293 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_schema_version: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_to_json()
	})
	if checksum != 9941 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_to_json: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_witness_names()
	})
	if checksum != 17499 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_witness_names: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_witness_signatures()
	})
	if checksum != 44263 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_runtimeirhandle_witness_signatures: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractruntimestate_address_bytes()
	})
	if checksum != 18581 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractruntimestate_address_bytes: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractruntimestate_address_hex()
	})
	if checksum != 50664 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractruntimestate_address_hex: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractruntimestate_apply_observed()
	})
	if checksum != 42307 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractruntimestate_apply_observed: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractruntimestate_current_state()
	})
	if checksum != 56882 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractruntimestate_current_state: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractruntimestate_last_observed_block_height()
	})
	if checksum != 42912 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractruntimestate_last_observed_block_height: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_contractruntimestate_last_observed_tx_id()
	})
	if checksum != 11976 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_contractruntimestate_last_observed_tx_id: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_method_witnesses_invoke()
	})
	if checksum != 42180 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_method_witnesses_invoke: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_constructor_contractstatehandle_from_bytes()
	})
	if checksum != 54482 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_constructor_contractstatehandle_from_bytes: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_constructor_contractstatehandle_from_bytes_with_schemas()
	})
	if checksum != 38762 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_constructor_contractstatehandle_from_bytes_with_schemas: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_constructor_contractstatehandle_from_hex()
	})
	if checksum != 14250 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_constructor_contractstatehandle_from_hex: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_constructor_contractstatehandle_from_hex_with_schemas()
	})
	if checksum != 20870 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_constructor_contractstatehandle_from_hex_with_schemas: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_constructor_irexecutable_from_cbor_slice()
	})
	if checksum != 65128 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_constructor_irexecutable_from_cbor_slice: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_constructor_irexecutable_from_path()
	})
	if checksum != 38451 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_constructor_irexecutable_from_path: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_constructor_runtimeirhandle_from_cbor()
	})
	if checksum != 6793 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_constructor_runtimeirhandle_from_cbor: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_constructor_runtimeirhandle_from_path()
	})
	if checksum != 45526 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_constructor_runtimeirhandle_from_path: UniFFI API checksum mismatch")
	}
	}
	{
	checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
		return C.uniffi_moonproof_runtime_ffi_checksum_constructor_contractruntimestate_new()
	})
	if checksum != 63802 {
		// If this happens try cleaning and rebuilding your project
		panic("moonproof_runtime_ffi: uniffi_moonproof_runtime_ffi_checksum_constructor_contractruntimestate_new: UniFFI API checksum mismatch")
	}
	}
}



type FfiConverterUint32 struct{}

var FfiConverterUint32INSTANCE = FfiConverterUint32{}

func (FfiConverterUint32) Lower(value uint32) C.uint32_t {
	return C.uint32_t(value)
}

func (FfiConverterUint32) Write(writer io.Writer, value uint32) {
	writeUint32(writer, value)
}

func (FfiConverterUint32) Lift(value C.uint32_t) uint32 {
	return uint32(value)
}

func (FfiConverterUint32) Read(reader io.Reader) uint32 {
	return readUint32(reader)
}

type FfiDestroyerUint32 struct {}

func (FfiDestroyerUint32) Destroy(_ uint32) {}

type FfiConverterUint64 struct{}

var FfiConverterUint64INSTANCE = FfiConverterUint64{}

func (FfiConverterUint64) Lower(value uint64) C.uint64_t {
	return C.uint64_t(value)
}

func (FfiConverterUint64) Write(writer io.Writer, value uint64) {
	writeUint64(writer, value)
}

func (FfiConverterUint64) Lift(value C.uint64_t) uint64 {
	return uint64(value)
}

func (FfiConverterUint64) Read(reader io.Reader) uint64 {
	return readUint64(reader)
}

type FfiDestroyerUint64 struct {}

func (FfiDestroyerUint64) Destroy(_ uint64) {}

type FfiConverterInt64 struct{}

var FfiConverterInt64INSTANCE = FfiConverterInt64{}

func (FfiConverterInt64) Lower(value int64) C.int64_t {
	return C.int64_t(value)
}

func (FfiConverterInt64) Write(writer io.Writer, value int64) {
	writeInt64(writer, value)
}

func (FfiConverterInt64) Lift(value C.int64_t) int64 {
	return int64(value)
}

func (FfiConverterInt64) Read(reader io.Reader) int64 {
	return readInt64(reader)
}

type FfiDestroyerInt64 struct {}

func (FfiDestroyerInt64) Destroy(_ int64) {}

type FfiConverterBool struct{}

var FfiConverterBoolINSTANCE = FfiConverterBool{}

func (FfiConverterBool) Lower(value bool) C.int8_t {
	if value {
		return C.int8_t(1)
	}
	return C.int8_t(0)
}

func (FfiConverterBool) Write(writer io.Writer, value bool) {
	if value {
		writeInt8(writer, 1)
	} else {
		writeInt8(writer, 0)
	}
}

func (FfiConverterBool) Lift(value C.int8_t) bool {
	return value != 0
}

func (FfiConverterBool) Read(reader io.Reader) bool {
	return readInt8(reader) != 0
}

type FfiDestroyerBool struct {}

func (FfiDestroyerBool) Destroy(_ bool) {}

type FfiConverterString struct{}

var FfiConverterStringINSTANCE = FfiConverterString{}

func (FfiConverterString) Lift(rb RustBufferI) string {
	defer rb.Free()
	reader := rb.AsReader()
	b, err := io.ReadAll(reader)
	if err != nil {
		panic(fmt.Errorf("reading reader: %w", err))
	}
	return string(b)
}

func (FfiConverterString) Read(reader io.Reader) string {
	length := readInt32(reader)
	buffer := make([]byte, length)
	read_length, err := reader.Read(buffer)
	if err != nil && err != io.EOF {
		panic(err)
	}
	if read_length != int(length) {
		panic(fmt.Errorf("bad read length when reading string, expected %d, read %d", length, read_length))
	}
	return string(buffer)
}

func (FfiConverterString) Lower(value string) C.RustBuffer {
	return stringToRustBuffer(value)
}

func (c FfiConverterString) LowerExternal(value string) ExternalCRustBuffer {
	return RustBufferFromC(stringToRustBuffer(value))
}

func (FfiConverterString) Write(writer io.Writer, value string) {
	if len(value) > math.MaxInt32 {
		panic("String is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	write_length, err := io.WriteString(writer, value)
	if err != nil {
		panic(err)
	}
	if write_length != len(value) {
		panic(fmt.Errorf("bad write length when writing string, expected %d, written %d", len(value), write_length))
	}
}

type FfiDestroyerString struct {}

func (FfiDestroyerString) Destroy(_ string) {}

type FfiConverterBytes struct{}

var FfiConverterBytesINSTANCE = FfiConverterBytes{}

func (c FfiConverterBytes) Lower(value []byte) C.RustBuffer {
	return LowerIntoRustBuffer[[]byte](c, value)
}

func (c FfiConverterBytes) LowerExternal(value []byte) ExternalCRustBuffer {
	return RustBufferFromC(c.Lower(value))
}

func (c FfiConverterBytes) Write(writer io.Writer, value []byte) {
	if len(value) > math.MaxInt32 {
		panic("[]byte is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	write_length, err := writer.Write(value)
	if err != nil {
		panic(err)
	}
	if write_length != len(value) {
		panic(fmt.Errorf("bad write length when writing []byte, expected %d, written %d", len(value), write_length))
	}
}

func (c FfiConverterBytes) Lift(rb RustBufferI) []byte {
	return LiftFromRustBuffer[[]byte](c, rb)
}

func (c FfiConverterBytes) Read(reader io.Reader) []byte {
	length := readInt32(reader)
	buffer := make([]byte, length)
	read_length, err := reader.Read(buffer)
	if err != nil && err != io.EOF {
		panic(err)
	}
	if read_length != int(length) {
		panic(fmt.Errorf("bad read length when reading []byte, expected %d, read %d", length, read_length))
	}
	return buffer
}

type FfiDestroyerBytes struct {}

func (FfiDestroyerBytes) Destroy(_ []byte) {}



// Below is an implementation of synchronization requirements outlined in the link.
// https://github.com/mozilla/uniffi-rs/blob/0dc031132d9493ca812c3af6e7dd60ad2ea95bf0/uniffi_bindgen/src/bindings/kotlin/templates/ObjectRuntime.kt#L31

type FfiObject struct {
	handle C.uint64_t
	callCounter atomic.Int64
	cloneFunction func(C.uint64_t, *C.RustCallStatus) C.uint64_t
	freeFunction func(C.uint64_t, *C.RustCallStatus)
	destroyed atomic.Bool
}

func newFfiObject(
	handle C.uint64_t,
	cloneFunction func(C.uint64_t, *C.RustCallStatus) C.uint64_t,
	freeFunction func(C.uint64_t, *C.RustCallStatus),
) FfiObject {
	return FfiObject {
		handle: handle,
		cloneFunction: cloneFunction,
		freeFunction: freeFunction,
	}
}

func (ffiObject *FfiObject)incrementPointer(debugName string) C.uint64_t {
	for {
		counter := ffiObject.callCounter.Load()
		if counter <= -1 {
			panic(fmt.Errorf("%v object has already been destroyed", debugName))
		}
		if counter == math.MaxInt64 {
			panic(fmt.Errorf("%v object call counter would overflow", debugName))
		}
		if ffiObject.callCounter.CompareAndSwap(counter, counter + 1) {
			break
		}
	}

	return rustCall(func(status *C.RustCallStatus) C.uint64_t {
		return ffiObject.cloneFunction(ffiObject.handle, status)
	})
}

func (ffiObject *FfiObject)decrementPointer() {
	if ffiObject.callCounter.Add(-1) == -1 {
		ffiObject.freeRustArcPtr()
	}
}

func (ffiObject *FfiObject)destroy() {
	if ffiObject.destroyed.CompareAndSwap(false, true) {
		if ffiObject.callCounter.Add(-1) == -1 {
			ffiObject.freeRustArcPtr()
		}
	}
}

func (ffiObject *FfiObject)freeRustArcPtr() {
	if ffiObject.handle == 0 {
		return
	}
	rustCall(func(status *C.RustCallStatus) int32 {
		ffiObject.freeFunction(ffiObject.handle, status)
		return 0
	})
}
type ContractRuntimeStateInterface interface {
	// Tagged-serialized contract address bytes (the raw 32-byte form).
	AddressBytes() []byte
	// Lower-case 64-char hex of the contract address.
	AddressHex() string
	// Fold a newly-observed `contractAction` tick — updates the state
	// and the `(tx_id, block_height)` markers if they are
	// monotonically newer.
	ApplyObserved(newState *ContractStateHandle, txId int64, blockHeight int64) 
	// Current (latest-observed) `ContractState` as a
	// [`ContractStateHandle`].
	CurrentState() *ContractStateHandle
	// Block height of the most recently folded tick.
	LastObservedBlockHeight() *int64
	// Tx id of the most recently folded `contractAction` tick.
	LastObservedTxId() *int64
}
type ContractRuntimeState struct {
	ffiObject FfiObject
}
// Construct from a contract address (32 raw bytes OR
// tagged-serialized) and an initial [`ContractStateHandle`].
func NewContractRuntimeState(addressBytes []byte, initialState *ContractStateHandle) (*ContractRuntimeState, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) C.uint64_t {
		return C.uniffi_moonproof_runtime_ffi_fn_constructor_contractruntimestate_new(FfiConverterBytesINSTANCE.Lower(addressBytes), FfiConverterContractStateHandleINSTANCE.Lower(initialState),_uniffiStatus)
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue *ContractRuntimeState
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterContractRuntimeStateINSTANCE.Lift(_uniffiRV), nil
		}
}




// Tagged-serialized contract address bytes (the raw 32-byte form).
func (_self *ContractRuntimeState) AddressBytes() []byte {
	_pointer := _self.ffiObject.incrementPointer("*ContractRuntimeState")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterBytesINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_contractruntimestate_address_bytes(
		_pointer,_uniffiStatus),
	}
	}))
}

// Lower-case 64-char hex of the contract address.
func (_self *ContractRuntimeState) AddressHex() string {
	_pointer := _self.ffiObject.incrementPointer("*ContractRuntimeState")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterStringINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_contractruntimestate_address_hex(
		_pointer,_uniffiStatus),
	}
	}))
}

// Fold a newly-observed `contractAction` tick — updates the state
// and the `(tx_id, block_height)` markers if they are
// monotonically newer.
func (_self *ContractRuntimeState) ApplyObserved(newState *ContractStateHandle, txId int64, blockHeight int64)  {
	_pointer := _self.ffiObject.incrementPointer("*ContractRuntimeState")
	defer _self.ffiObject.decrementPointer()
	rustCall(func(_uniffiStatus *C.RustCallStatus) bool {
		C.uniffi_moonproof_runtime_ffi_fn_method_contractruntimestate_apply_observed(
		_pointer,FfiConverterContractStateHandleINSTANCE.Lower(newState), FfiConverterInt64INSTANCE.Lower(txId), FfiConverterInt64INSTANCE.Lower(blockHeight),_uniffiStatus)
		return false
	})
}

// Current (latest-observed) `ContractState` as a
// [`ContractStateHandle`].
func (_self *ContractRuntimeState) CurrentState() *ContractStateHandle {
	_pointer := _self.ffiObject.incrementPointer("*ContractRuntimeState")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterContractStateHandleINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint64_t {
		return C.uniffi_moonproof_runtime_ffi_fn_method_contractruntimestate_current_state(
		_pointer,_uniffiStatus)
	}))
}

// Block height of the most recently folded tick.
func (_self *ContractRuntimeState) LastObservedBlockHeight() *int64 {
	_pointer := _self.ffiObject.incrementPointer("*ContractRuntimeState")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterOptionalInt64INSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_contractruntimestate_last_observed_block_height(
		_pointer,_uniffiStatus),
	}
	}))
}

// Tx id of the most recently folded `contractAction` tick.
func (_self *ContractRuntimeState) LastObservedTxId() *int64 {
	_pointer := _self.ffiObject.incrementPointer("*ContractRuntimeState")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterOptionalInt64INSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_contractruntimestate_last_observed_tx_id(
		_pointer,_uniffiStatus),
	}
	}))
}
func (object *ContractRuntimeState) Destroy() {
	runtime.SetFinalizer(object, nil)
	object.ffiObject.destroy()
}

type FfiConverterContractRuntimeState struct {}

var FfiConverterContractRuntimeStateINSTANCE = FfiConverterContractRuntimeState{}


func (c FfiConverterContractRuntimeState) Lift(handle C.uint64_t) *ContractRuntimeState {
	result := &ContractRuntimeState {
		newFfiObject(
			handle,
			func(handle C.uint64_t, status *C.RustCallStatus) C.uint64_t {
				return C.uniffi_moonproof_runtime_ffi_fn_clone_contractruntimestate(handle, status)
			},
			func(handle C.uint64_t, status *C.RustCallStatus) {
				C.uniffi_moonproof_runtime_ffi_fn_free_contractruntimestate(handle, status)
			},
		),
	}
	runtime.SetFinalizer(result, (*ContractRuntimeState).Destroy)
	return result
}

func (c FfiConverterContractRuntimeState) Read(reader io.Reader) *ContractRuntimeState {
	return c.Lift(C.uint64_t(readUint64(reader)))
}

func (c FfiConverterContractRuntimeState) Lower(value *ContractRuntimeState) C.uint64_t {
	// TODO: this is bad - all synchronization from ObjectRuntime.go is discarded here,
	// because the handle will be decremented immediately after this function returns,
	// and someone will be left holding onto a non-locked handle.
	handle := value.ffiObject.incrementPointer("*ContractRuntimeState")
	defer value.ffiObject.decrementPointer()
	return handle
}

func (c FfiConverterContractRuntimeState) Write(writer io.Writer, value *ContractRuntimeState) {
	writeUint64(writer, uint64(c.Lower(value)))
}

func LiftFromExternalContractRuntimeState(handle uint64) *ContractRuntimeState {
	return FfiConverterContractRuntimeStateINSTANCE.Lift(C.uint64_t(handle))
}

func LowerToExternalContractRuntimeState(value *ContractRuntimeState) uint64 {
	return uint64(FfiConverterContractRuntimeStateINSTANCE.Lower(value))
}

type FfiDestroyerContractRuntimeState struct {}

func (_ FfiDestroyerContractRuntimeState) Destroy(value *ContractRuntimeState) {
		value.Destroy()
}



type ContractStateHandleInterface interface {
	// Untyped read — returns the inline `StateValue` at `index`
	// reified via the ad-hoc descriptor JSON the caller supplies.
	// Independent of bound schemas; useful for tooling / introspection.
	ProjectFieldAsRuntimeValue(index uint32, descriptorJson string) (RuntimeValue, error)
	// Read a `Cell<T>`-storage ledger field at `index`. Requires
	// schemas bound via [`from_bytes_with_schemas`].
	ReadCellField(index uint32) (RuntimeValue, error)
	// Read a `Counter`-storage ledger field at `index`. Returns the
	// counter value as a decimal string (UniFFI bindings have no
	// native u128). Schema-independent — works on schema-less
	// handles too.
	ReadCounterField(index uint32) (string, error)
	// Read a `HistoricMerkleTree<depth, T>`-storage ledger field at
	// `index`. Schema-independent.
	ReadHistoricMerkleTreeField(index uint32) (HistoricMerkleTreeSnapshot, error)
	// Read a `List<T>`-storage ledger field at `index`. Requires
	// schemas bound via [`from_bytes_with_schemas`].
	ReadListField(index uint32) ([]RuntimeValue, error)
	// Read a `Map<K, V>`-storage ledger field at `index`. Returns one
	// `MapEntry` per stored key. Empty value buffer (the on-chain
	// `Set<T>` = `Map<T, Null>` pattern) decodes as `Null`. Requires
	// schemas bound via [`from_bytes_with_schemas`].
	ReadMapField(index uint32) ([]MapEntry, error)
	// Read a `MerkleTree<depth, T>`-storage ledger field at `index`.
	// Schema-independent.
	ReadMerkleTreeField(index uint32) (MerkleTreeSnapshot, error)
	// Read a `Set<T>`-storage ledger field at `index`. Requires
	// schemas bound via [`from_bytes_with_schemas`].
	ReadSetField(index uint32) ([]RuntimeValue, error)
	ToBytes() ([]byte, error)
	ToHex() (string, error)
}
type ContractStateHandle struct {
	ffiObject FfiObject
}


// Construct from tagged-serialized bytes. Schema-less.
func ContractStateHandleFromBytes(bytes []byte) (*ContractStateHandle, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) C.uint64_t {
		return C.uniffi_moonproof_runtime_ffi_fn_constructor_contractstatehandle_from_bytes(FfiConverterBytesINSTANCE.Lower(bytes),_uniffiStatus)
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue *ContractStateHandle
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterContractStateHandleINSTANCE.Lift(_uniffiRV), nil
		}
}

// Construct from tagged-serialized bytes plus the executable's
// parsed-once ledger schemas. Required for typed
// `read_cell_field` / `read_map_field` / `read_set_field` /
// `read_list_field` dispatch.
func ContractStateHandleFromBytesWithSchemas(bytes []byte, schemas *LedgerSchemasHandle) (*ContractStateHandle, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) C.uint64_t {
		return C.uniffi_moonproof_runtime_ffi_fn_constructor_contractstatehandle_from_bytes_with_schemas(FfiConverterBytesINSTANCE.Lower(bytes), FfiConverterLedgerSchemasHandleINSTANCE.Lower(schemas),_uniffiStatus)
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue *ContractStateHandle
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterContractStateHandleINSTANCE.Lift(_uniffiRV), nil
		}
}

// Construct from a hex-encoded tagged-serialized `ContractState`.
// Schema-less — call `from_hex_with_schemas` to bind ledger
// schemas needed by `read_cell_field` / `read_map_field` / etc.
func ContractStateHandleFromHex(hexStr string) (*ContractStateHandle, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) C.uint64_t {
		return C.uniffi_moonproof_runtime_ffi_fn_constructor_contractstatehandle_from_hex(FfiConverterStringINSTANCE.Lower(hexStr),_uniffiStatus)
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue *ContractStateHandle
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterContractStateHandleINSTANCE.Lift(_uniffiRV), nil
		}
}

// Hex-encoded variant of [`from_bytes_with_schemas`].
func ContractStateHandleFromHexWithSchemas(hexStr string, schemas *LedgerSchemasHandle) (*ContractStateHandle, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) C.uint64_t {
		return C.uniffi_moonproof_runtime_ffi_fn_constructor_contractstatehandle_from_hex_with_schemas(FfiConverterStringINSTANCE.Lower(hexStr), FfiConverterLedgerSchemasHandleINSTANCE.Lower(schemas),_uniffiStatus)
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue *ContractStateHandle
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterContractStateHandleINSTANCE.Lift(_uniffiRV), nil
		}
}



// Untyped read — returns the inline `StateValue` at `index`
// reified via the ad-hoc descriptor JSON the caller supplies.
// Independent of bound schemas; useful for tooling / introspection.
func (_self *ContractStateHandle) ProjectFieldAsRuntimeValue(index uint32, descriptorJson string) (RuntimeValue, error) {
	_pointer := _self.ffiObject.incrementPointer("*ContractStateHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_contractstatehandle_project_field_as_runtime_value(
		_pointer,FfiConverterUint32INSTANCE.Lower(index), FfiConverterStringINSTANCE.Lower(descriptorJson),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue RuntimeValue
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterRuntimeValueINSTANCE.Lift(_uniffiRV), nil
		}
}

// Read a `Cell<T>`-storage ledger field at `index`. Requires
// schemas bound via [`from_bytes_with_schemas`].
func (_self *ContractStateHandle) ReadCellField(index uint32) (RuntimeValue, error) {
	_pointer := _self.ffiObject.incrementPointer("*ContractStateHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_contractstatehandle_read_cell_field(
		_pointer,FfiConverterUint32INSTANCE.Lower(index),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue RuntimeValue
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterRuntimeValueINSTANCE.Lift(_uniffiRV), nil
		}
}

// Read a `Counter`-storage ledger field at `index`. Returns the
// counter value as a decimal string (UniFFI bindings have no
// native u128). Schema-independent — works on schema-less
// handles too.
func (_self *ContractStateHandle) ReadCounterField(index uint32) (string, error) {
	_pointer := _self.ffiObject.incrementPointer("*ContractStateHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_contractstatehandle_read_counter_field(
		_pointer,FfiConverterUint32INSTANCE.Lower(index),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue string
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterStringINSTANCE.Lift(_uniffiRV), nil
		}
}

// Read a `HistoricMerkleTree<depth, T>`-storage ledger field at
// `index`. Schema-independent.
func (_self *ContractStateHandle) ReadHistoricMerkleTreeField(index uint32) (HistoricMerkleTreeSnapshot, error) {
	_pointer := _self.ffiObject.incrementPointer("*ContractStateHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_contractstatehandle_read_historic_merkle_tree_field(
		_pointer,FfiConverterUint32INSTANCE.Lower(index),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue HistoricMerkleTreeSnapshot
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterHistoricMerkleTreeSnapshotINSTANCE.Lift(_uniffiRV), nil
		}
}

// Read a `List<T>`-storage ledger field at `index`. Requires
// schemas bound via [`from_bytes_with_schemas`].
func (_self *ContractStateHandle) ReadListField(index uint32) ([]RuntimeValue, error) {
	_pointer := _self.ffiObject.incrementPointer("*ContractStateHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_contractstatehandle_read_list_field(
		_pointer,FfiConverterUint32INSTANCE.Lower(index),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []RuntimeValue
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterSequenceRuntimeValueINSTANCE.Lift(_uniffiRV), nil
		}
}

// Read a `Map<K, V>`-storage ledger field at `index`. Returns one
// `MapEntry` per stored key. Empty value buffer (the on-chain
// `Set<T>` = `Map<T, Null>` pattern) decodes as `Null`. Requires
// schemas bound via [`from_bytes_with_schemas`].
func (_self *ContractStateHandle) ReadMapField(index uint32) ([]MapEntry, error) {
	_pointer := _self.ffiObject.incrementPointer("*ContractStateHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_contractstatehandle_read_map_field(
		_pointer,FfiConverterUint32INSTANCE.Lower(index),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []MapEntry
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterSequenceMapEntryINSTANCE.Lift(_uniffiRV), nil
		}
}

// Read a `MerkleTree<depth, T>`-storage ledger field at `index`.
// Schema-independent.
func (_self *ContractStateHandle) ReadMerkleTreeField(index uint32) (MerkleTreeSnapshot, error) {
	_pointer := _self.ffiObject.incrementPointer("*ContractStateHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_contractstatehandle_read_merkle_tree_field(
		_pointer,FfiConverterUint32INSTANCE.Lower(index),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue MerkleTreeSnapshot
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterMerkleTreeSnapshotINSTANCE.Lift(_uniffiRV), nil
		}
}

// Read a `Set<T>`-storage ledger field at `index`. Requires
// schemas bound via [`from_bytes_with_schemas`].
func (_self *ContractStateHandle) ReadSetField(index uint32) ([]RuntimeValue, error) {
	_pointer := _self.ffiObject.incrementPointer("*ContractStateHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_contractstatehandle_read_set_field(
		_pointer,FfiConverterUint32INSTANCE.Lower(index),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []RuntimeValue
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterSequenceRuntimeValueINSTANCE.Lift(_uniffiRV), nil
		}
}

func (_self *ContractStateHandle) ToBytes() ([]byte, error) {
	_pointer := _self.ffiObject.incrementPointer("*ContractStateHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_contractstatehandle_to_bytes(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []byte
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterBytesINSTANCE.Lift(_uniffiRV), nil
		}
}

func (_self *ContractStateHandle) ToHex() (string, error) {
	_pointer := _self.ffiObject.incrementPointer("*ContractStateHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_contractstatehandle_to_hex(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue string
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterStringINSTANCE.Lift(_uniffiRV), nil
		}
}
func (object *ContractStateHandle) Destroy() {
	runtime.SetFinalizer(object, nil)
	object.ffiObject.destroy()
}

type FfiConverterContractStateHandle struct {}

var FfiConverterContractStateHandleINSTANCE = FfiConverterContractStateHandle{}


func (c FfiConverterContractStateHandle) Lift(handle C.uint64_t) *ContractStateHandle {
	result := &ContractStateHandle {
		newFfiObject(
			handle,
			func(handle C.uint64_t, status *C.RustCallStatus) C.uint64_t {
				return C.uniffi_moonproof_runtime_ffi_fn_clone_contractstatehandle(handle, status)
			},
			func(handle C.uint64_t, status *C.RustCallStatus) {
				C.uniffi_moonproof_runtime_ffi_fn_free_contractstatehandle(handle, status)
			},
		),
	}
	runtime.SetFinalizer(result, (*ContractStateHandle).Destroy)
	return result
}

func (c FfiConverterContractStateHandle) Read(reader io.Reader) *ContractStateHandle {
	return c.Lift(C.uint64_t(readUint64(reader)))
}

func (c FfiConverterContractStateHandle) Lower(value *ContractStateHandle) C.uint64_t {
	// TODO: this is bad - all synchronization from ObjectRuntime.go is discarded here,
	// because the handle will be decremented immediately after this function returns,
	// and someone will be left holding onto a non-locked handle.
	handle := value.ffiObject.incrementPointer("*ContractStateHandle")
	defer value.ffiObject.decrementPointer()
	return handle
}

func (c FfiConverterContractStateHandle) Write(writer io.Writer, value *ContractStateHandle) {
	writeUint64(writer, uint64(c.Lower(value)))
}

func LiftFromExternalContractStateHandle(handle uint64) *ContractStateHandle {
	return FfiConverterContractStateHandleINSTANCE.Lift(C.uint64_t(handle))
}

func LowerToExternalContractStateHandle(value *ContractStateHandle) uint64 {
	return uint64(FfiConverterContractStateHandleINSTANCE.Lower(value))
}

type FfiDestroyerContractStateHandle struct {}

func (_ FfiDestroyerContractStateHandle) Destroy(value *ContractStateHandle) {
		value.Destroy()
}



type IrExecutableInterface interface {
	// All circuit names declared by the IR.
	CircuitNames() []string
	// Run a provable circuit off-chain.
	ExecuteCircuit(circuitName string, ctx CircuitCallContextRecord, contractStateBytes []byte, args RuntimeValue) (ExecuteCircuitResultRecord, error)
	// Run the contract's constructor off-chain.
	Initialize(ctx ConstructorContextRecord, args RuntimeValue) (InitializeResultRecord, error)
	// All ledger field names declared by the IR.
	LedgerFieldNames() []string
	// Opaque handle to the parsed-once ledger schemas. Pass into
	// `ContractStateHandle::from_bytes_with_schemas` to build a
	// schema-aware state handle whose `read_*_field` methods need
	// no descriptor-JSON arg.
	LedgerSchemas() *LedgerSchemasHandle
	// Names of the IR's provable circuits (exported AND proof-bearing).
	ProvableCircuitIds() []string
	// All witness names declared by the IR.
	WitnessNames() []string
}
type IrExecutable struct {
	ffiObject FfiObject
}


// Build from a parsed `runtime-ir.cbor` byte slice + a host
// witnesses dispatcher.
func IrExecutableFromCborSlice(cbor []byte, witnesses Witnesses) (*IrExecutable, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) C.uint64_t {
		return C.uniffi_moonproof_runtime_ffi_fn_constructor_irexecutable_from_cbor_slice(FfiConverterBytesINSTANCE.Lower(cbor), FfiConverterWitnessesINSTANCE.Lower(witnesses),_uniffiStatus)
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue *IrExecutable
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterIrExecutableINSTANCE.Lift(_uniffiRV), nil
		}
}

// Build from a path on disk. (Available everywhere UniFFI runs;
// browser hosts route through the `from_cbor_slice` ctor over a
// fetched buffer.)
func IrExecutableFromPath(path string, witnesses Witnesses) (*IrExecutable, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) C.uint64_t {
		return C.uniffi_moonproof_runtime_ffi_fn_constructor_irexecutable_from_path(FfiConverterStringINSTANCE.Lower(path), FfiConverterWitnessesINSTANCE.Lower(witnesses),_uniffiStatus)
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue *IrExecutable
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterIrExecutableINSTANCE.Lift(_uniffiRV), nil
		}
}



// All circuit names declared by the IR.
func (_self *IrExecutable) CircuitNames() []string {
	_pointer := _self.ffiObject.incrementPointer("*IrExecutable")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterSequenceStringINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_irexecutable_circuit_names(
		_pointer,_uniffiStatus),
	}
	}))
}

// Run a provable circuit off-chain.
func (_self *IrExecutable) ExecuteCircuit(circuitName string, ctx CircuitCallContextRecord, contractStateBytes []byte, args RuntimeValue) (ExecuteCircuitResultRecord, error) {
	_pointer := _self.ffiObject.incrementPointer("*IrExecutable")
	defer _self.ffiObject.decrementPointer()
	 res, err :=uniffiRustCallAsync[*RuntimeError](
        FfiConverterRuntimeErrorINSTANCE,
		// completeFn
		func(handle C.uint64_t, status *C.RustCallStatus) RustBufferI {
			res := C.ffi_moonproof_runtime_ffi_rust_future_complete_rust_buffer(handle, status)
			return GoRustBuffer {
		inner: res,
	}
		},
		// liftFn
		func(ffi RustBufferI) ExecuteCircuitResultRecord {
			return FfiConverterExecuteCircuitResultRecordINSTANCE.Lift(ffi)
		},
		C.uniffi_moonproof_runtime_ffi_fn_method_irexecutable_execute_circuit(
		_pointer,FfiConverterStringINSTANCE.Lower(circuitName), FfiConverterCircuitCallContextRecordINSTANCE.Lower(ctx), FfiConverterBytesINSTANCE.Lower(contractStateBytes), FfiConverterRuntimeValueINSTANCE.Lower(args)),
		// pollFn
		func (handle C.uint64_t, continuation C.UniffiRustFutureContinuationCallback, data C.uint64_t) {
			C.ffi_moonproof_runtime_ffi_rust_future_poll_rust_buffer(handle, continuation, data)
		},
		// freeFn
		func (handle C.uint64_t) {
			C.ffi_moonproof_runtime_ffi_rust_future_free_rust_buffer(handle)
		},
	)

	if err == nil {
		return res, nil
	}

	return res, err 
}

// Run the contract's constructor off-chain.
func (_self *IrExecutable) Initialize(ctx ConstructorContextRecord, args RuntimeValue) (InitializeResultRecord, error) {
	_pointer := _self.ffiObject.incrementPointer("*IrExecutable")
	defer _self.ffiObject.decrementPointer()
	 res, err :=uniffiRustCallAsync[*RuntimeError](
        FfiConverterRuntimeErrorINSTANCE,
		// completeFn
		func(handle C.uint64_t, status *C.RustCallStatus) RustBufferI {
			res := C.ffi_moonproof_runtime_ffi_rust_future_complete_rust_buffer(handle, status)
			return GoRustBuffer {
		inner: res,
	}
		},
		// liftFn
		func(ffi RustBufferI) InitializeResultRecord {
			return FfiConverterInitializeResultRecordINSTANCE.Lift(ffi)
		},
		C.uniffi_moonproof_runtime_ffi_fn_method_irexecutable_initialize(
		_pointer,FfiConverterConstructorContextRecordINSTANCE.Lower(ctx), FfiConverterRuntimeValueINSTANCE.Lower(args)),
		// pollFn
		func (handle C.uint64_t, continuation C.UniffiRustFutureContinuationCallback, data C.uint64_t) {
			C.ffi_moonproof_runtime_ffi_rust_future_poll_rust_buffer(handle, continuation, data)
		},
		// freeFn
		func (handle C.uint64_t) {
			C.ffi_moonproof_runtime_ffi_rust_future_free_rust_buffer(handle)
		},
	)

	if err == nil {
		return res, nil
	}

	return res, err 
}

// All ledger field names declared by the IR.
func (_self *IrExecutable) LedgerFieldNames() []string {
	_pointer := _self.ffiObject.incrementPointer("*IrExecutable")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterSequenceStringINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_irexecutable_ledger_field_names(
		_pointer,_uniffiStatus),
	}
	}))
}

// Opaque handle to the parsed-once ledger schemas. Pass into
// `ContractStateHandle::from_bytes_with_schemas` to build a
// schema-aware state handle whose `read_*_field` methods need
// no descriptor-JSON arg.
func (_self *IrExecutable) LedgerSchemas() *LedgerSchemasHandle {
	_pointer := _self.ffiObject.incrementPointer("*IrExecutable")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterLedgerSchemasHandleINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint64_t {
		return C.uniffi_moonproof_runtime_ffi_fn_method_irexecutable_ledger_schemas(
		_pointer,_uniffiStatus)
	}))
}

// Names of the IR's provable circuits (exported AND proof-bearing).
func (_self *IrExecutable) ProvableCircuitIds() []string {
	_pointer := _self.ffiObject.incrementPointer("*IrExecutable")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterSequenceStringINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_irexecutable_provable_circuit_ids(
		_pointer,_uniffiStatus),
	}
	}))
}

// All witness names declared by the IR.
func (_self *IrExecutable) WitnessNames() []string {
	_pointer := _self.ffiObject.incrementPointer("*IrExecutable")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterSequenceStringINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_irexecutable_witness_names(
		_pointer,_uniffiStatus),
	}
	}))
}
func (object *IrExecutable) Destroy() {
	runtime.SetFinalizer(object, nil)
	object.ffiObject.destroy()
}

type FfiConverterIrExecutable struct {}

var FfiConverterIrExecutableINSTANCE = FfiConverterIrExecutable{}


func (c FfiConverterIrExecutable) Lift(handle C.uint64_t) *IrExecutable {
	result := &IrExecutable {
		newFfiObject(
			handle,
			func(handle C.uint64_t, status *C.RustCallStatus) C.uint64_t {
				return C.uniffi_moonproof_runtime_ffi_fn_clone_irexecutable(handle, status)
			},
			func(handle C.uint64_t, status *C.RustCallStatus) {
				C.uniffi_moonproof_runtime_ffi_fn_free_irexecutable(handle, status)
			},
		),
	}
	runtime.SetFinalizer(result, (*IrExecutable).Destroy)
	return result
}

func (c FfiConverterIrExecutable) Read(reader io.Reader) *IrExecutable {
	return c.Lift(C.uint64_t(readUint64(reader)))
}

func (c FfiConverterIrExecutable) Lower(value *IrExecutable) C.uint64_t {
	// TODO: this is bad - all synchronization from ObjectRuntime.go is discarded here,
	// because the handle will be decremented immediately after this function returns,
	// and someone will be left holding onto a non-locked handle.
	handle := value.ffiObject.incrementPointer("*IrExecutable")
	defer value.ffiObject.decrementPointer()
	return handle
}

func (c FfiConverterIrExecutable) Write(writer io.Writer, value *IrExecutable) {
	writeUint64(writer, uint64(c.Lower(value)))
}

func LiftFromExternalIrExecutable(handle uint64) *IrExecutable {
	return FfiConverterIrExecutableINSTANCE.Lift(C.uint64_t(handle))
}

func LowerToExternalIrExecutable(value *IrExecutable) uint64 {
	return uint64(FfiConverterIrExecutableINSTANCE.Lower(value))
}

type FfiDestroyerIrExecutable struct {}

func (_ FfiDestroyerIrExecutable) Destroy(value *IrExecutable) {
		value.Destroy()
}



// Opaque handle around the parsed-once `Vec<LedgerFieldSchema>` an
// `IrExecutable` carries. Hosts only pass it through —
// `ContractStateHandle::from_bytes_with_schemas` consumes it, no
// introspection needed.
type LedgerSchemasHandleInterface interface {
}
// Opaque handle around the parsed-once `Vec<LedgerFieldSchema>` an
// `IrExecutable` carries. Hosts only pass it through —
// `ContractStateHandle::from_bytes_with_schemas` consumes it, no
// introspection needed.
type LedgerSchemasHandle struct {
	ffiObject FfiObject
}



func (object *LedgerSchemasHandle) Destroy() {
	runtime.SetFinalizer(object, nil)
	object.ffiObject.destroy()
}

type FfiConverterLedgerSchemasHandle struct {}

var FfiConverterLedgerSchemasHandleINSTANCE = FfiConverterLedgerSchemasHandle{}


func (c FfiConverterLedgerSchemasHandle) Lift(handle C.uint64_t) *LedgerSchemasHandle {
	result := &LedgerSchemasHandle {
		newFfiObject(
			handle,
			func(handle C.uint64_t, status *C.RustCallStatus) C.uint64_t {
				return C.uniffi_moonproof_runtime_ffi_fn_clone_ledgerschemashandle(handle, status)
			},
			func(handle C.uint64_t, status *C.RustCallStatus) {
				C.uniffi_moonproof_runtime_ffi_fn_free_ledgerschemashandle(handle, status)
			},
		),
	}
	runtime.SetFinalizer(result, (*LedgerSchemasHandle).Destroy)
	return result
}

func (c FfiConverterLedgerSchemasHandle) Read(reader io.Reader) *LedgerSchemasHandle {
	return c.Lift(C.uint64_t(readUint64(reader)))
}

func (c FfiConverterLedgerSchemasHandle) Lower(value *LedgerSchemasHandle) C.uint64_t {
	// TODO: this is bad - all synchronization from ObjectRuntime.go is discarded here,
	// because the handle will be decremented immediately after this function returns,
	// and someone will be left holding onto a non-locked handle.
	handle := value.ffiObject.incrementPointer("*LedgerSchemasHandle")
	defer value.ffiObject.decrementPointer()
	return handle
}

func (c FfiConverterLedgerSchemasHandle) Write(writer io.Writer, value *LedgerSchemasHandle) {
	writeUint64(writer, uint64(c.Lower(value)))
}

func LiftFromExternalLedgerSchemasHandle(handle uint64) *LedgerSchemasHandle {
	return FfiConverterLedgerSchemasHandleINSTANCE.Lift(C.uint64_t(handle))
}

func LowerToExternalLedgerSchemasHandle(value *LedgerSchemasHandle) uint64 {
	return uint64(FfiConverterLedgerSchemasHandleINSTANCE.Lower(value))
}

type FfiDestroyerLedgerSchemasHandle struct {}

func (_ FfiDestroyerLedgerSchemasHandle) Destroy(value *LedgerSchemasHandle) {
		value.Destroy()
}



// Opaque parsed runtime-ir.cbor handle.
type RuntimeIrHandleInterface interface {
	// Names of every circuit declared in the IR.
	CircuitNames() []string
	// Typed signatures of every circuit (provable + pure). Filter on
	// `proof` / `pure` / `exported` to narrow.
	CircuitSignatures() ([]CircuitSignature, error)
	CompilerVersion() string
	// Argument signatures for the contract's constructor.
	ConstructorArguments() ([]ArgumentSignature, error)
	// JSON-encoded constructor block (arguments, initial-state, body).
	ConstructorJson() (string, error)
	// Top-level metadata block.
	ContractMetadata() ContractMetadata
	// Look up a named descriptor by name.
	DescriptorByName(name string) (*string, error)
	// Named type descriptors from the IR's `descriptors` map. Order
	// matches the IR's `IndexMap` insertion order.
	DescriptorEntries() ([]DescriptorEntry, error)
	LanguageVersion() string
	// Names of every ledger field declared in the IR (in declaration
	// order — index N corresponds to field N).
	LedgerFieldNames() []string
	// Ledger schema fields, one entry per top-level ledger declaration.
	LedgerFields() ([]LedgerFieldInfo, error)
	// Names of every native declared in the IR.
	NativeNames() []string
	// Signatures of every host-symbol-bound native function.
	NativeSignatures() ([]NativeSignature, error)
	// Names of the IR's provable circuits (exported AND proof-bearing).
	ProvableCircuitIds() []CircuitId
	RuntimeVersion() string
	SchemaVersion() uint32
	// Re-emit the parsed IR back to a JSON string.
	ToJson() (string, error)
	// Names of every witness the contract may call.
	WitnessNames() []string
	// Typed signatures of every witness.
	WitnessSignatures() ([]WitnessSignature, error)
}
// Opaque parsed runtime-ir.cbor handle.
type RuntimeIrHandle struct {
	ffiObject FfiObject
}


// Parse a runtime-ir CBOR byte buffer.
func RuntimeIrHandleFromCbor(bytes []byte) (*RuntimeIrHandle, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) C.uint64_t {
		return C.uniffi_moonproof_runtime_ffi_fn_constructor_runtimeirhandle_from_cbor(FfiConverterBytesINSTANCE.Lower(bytes),_uniffiStatus)
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue *RuntimeIrHandle
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterRuntimeIrHandleINSTANCE.Lift(_uniffiRV), nil
		}
}

// Parse a runtime-ir.cbor file from disk.
func RuntimeIrHandleFromPath(path string) (*RuntimeIrHandle, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) C.uint64_t {
		return C.uniffi_moonproof_runtime_ffi_fn_constructor_runtimeirhandle_from_path(FfiConverterStringINSTANCE.Lower(path),_uniffiStatus)
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue *RuntimeIrHandle
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterRuntimeIrHandleINSTANCE.Lift(_uniffiRV), nil
		}
}



// Names of every circuit declared in the IR.
func (_self *RuntimeIrHandle) CircuitNames() []string {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterSequenceStringINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_circuit_names(
		_pointer,_uniffiStatus),
	}
	}))
}

// Typed signatures of every circuit (provable + pure). Filter on
// `proof` / `pure` / `exported` to narrow.
func (_self *RuntimeIrHandle) CircuitSignatures() ([]CircuitSignature, error) {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_circuit_signatures(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []CircuitSignature
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterSequenceCircuitSignatureINSTANCE.Lift(_uniffiRV), nil
		}
}

func (_self *RuntimeIrHandle) CompilerVersion() string {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterStringINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_compiler_version(
		_pointer,_uniffiStatus),
	}
	}))
}

// Argument signatures for the contract's constructor.
func (_self *RuntimeIrHandle) ConstructorArguments() ([]ArgumentSignature, error) {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_constructor_arguments(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []ArgumentSignature
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterSequenceArgumentSignatureINSTANCE.Lift(_uniffiRV), nil
		}
}

// JSON-encoded constructor block (arguments, initial-state, body).
func (_self *RuntimeIrHandle) ConstructorJson() (string, error) {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_constructor_json(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue string
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterStringINSTANCE.Lift(_uniffiRV), nil
		}
}

// Top-level metadata block.
func (_self *RuntimeIrHandle) ContractMetadata() ContractMetadata {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterContractMetadataINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_contract_metadata(
		_pointer,_uniffiStatus),
	}
	}))
}

// Look up a named descriptor by name.
func (_self *RuntimeIrHandle) DescriptorByName(name string) (*string, error) {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_descriptor_by_name(
		_pointer,FfiConverterStringINSTANCE.Lower(name),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue *string
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterOptionalStringINSTANCE.Lift(_uniffiRV), nil
		}
}

// Named type descriptors from the IR's `descriptors` map. Order
// matches the IR's `IndexMap` insertion order.
func (_self *RuntimeIrHandle) DescriptorEntries() ([]DescriptorEntry, error) {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_descriptor_entries(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []DescriptorEntry
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterSequenceDescriptorEntryINSTANCE.Lift(_uniffiRV), nil
		}
}

func (_self *RuntimeIrHandle) LanguageVersion() string {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterStringINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_language_version(
		_pointer,_uniffiStatus),
	}
	}))
}

// Names of every ledger field declared in the IR (in declaration
// order — index N corresponds to field N).
func (_self *RuntimeIrHandle) LedgerFieldNames() []string {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterSequenceStringINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_ledger_field_names(
		_pointer,_uniffiStatus),
	}
	}))
}

// Ledger schema fields, one entry per top-level ledger declaration.
func (_self *RuntimeIrHandle) LedgerFields() ([]LedgerFieldInfo, error) {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_ledger_fields(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []LedgerFieldInfo
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterSequenceLedgerFieldInfoINSTANCE.Lift(_uniffiRV), nil
		}
}

// Names of every native declared in the IR.
func (_self *RuntimeIrHandle) NativeNames() []string {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterSequenceStringINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_native_names(
		_pointer,_uniffiStatus),
	}
	}))
}

// Signatures of every host-symbol-bound native function.
func (_self *RuntimeIrHandle) NativeSignatures() ([]NativeSignature, error) {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_native_signatures(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []NativeSignature
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterSequenceNativeSignatureINSTANCE.Lift(_uniffiRV), nil
		}
}

// Names of the IR's provable circuits (exported AND proof-bearing).
func (_self *RuntimeIrHandle) ProvableCircuitIds() []CircuitId {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterSequenceCircuitIdINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_provable_circuit_ids(
		_pointer,_uniffiStatus),
	}
	}))
}

func (_self *RuntimeIrHandle) RuntimeVersion() string {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterStringINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_runtime_version(
		_pointer,_uniffiStatus),
	}
	}))
}

func (_self *RuntimeIrHandle) SchemaVersion() uint32 {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterUint32INSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint32_t {
		return C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_schema_version(
		_pointer,_uniffiStatus)
	}))
}

// Re-emit the parsed IR back to a JSON string.
func (_self *RuntimeIrHandle) ToJson() (string, error) {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_to_json(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue string
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterStringINSTANCE.Lift(_uniffiRV), nil
		}
}

// Names of every witness the contract may call.
func (_self *RuntimeIrHandle) WitnessNames() []string {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterSequenceStringINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_witness_names(
		_pointer,_uniffiStatus),
	}
	}))
}

// Typed signatures of every witness.
func (_self *RuntimeIrHandle) WitnessSignatures() ([]WitnessSignature, error) {
	_pointer := _self.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_runtimeirhandle_witness_signatures(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []WitnessSignature
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterSequenceWitnessSignatureINSTANCE.Lift(_uniffiRV), nil
		}
}
func (object *RuntimeIrHandle) Destroy() {
	runtime.SetFinalizer(object, nil)
	object.ffiObject.destroy()
}

type FfiConverterRuntimeIrHandle struct {}

var FfiConverterRuntimeIrHandleINSTANCE = FfiConverterRuntimeIrHandle{}


func (c FfiConverterRuntimeIrHandle) Lift(handle C.uint64_t) *RuntimeIrHandle {
	result := &RuntimeIrHandle {
		newFfiObject(
			handle,
			func(handle C.uint64_t, status *C.RustCallStatus) C.uint64_t {
				return C.uniffi_moonproof_runtime_ffi_fn_clone_runtimeirhandle(handle, status)
			},
			func(handle C.uint64_t, status *C.RustCallStatus) {
				C.uniffi_moonproof_runtime_ffi_fn_free_runtimeirhandle(handle, status)
			},
		),
	}
	runtime.SetFinalizer(result, (*RuntimeIrHandle).Destroy)
	return result
}

func (c FfiConverterRuntimeIrHandle) Read(reader io.Reader) *RuntimeIrHandle {
	return c.Lift(C.uint64_t(readUint64(reader)))
}

func (c FfiConverterRuntimeIrHandle) Lower(value *RuntimeIrHandle) C.uint64_t {
	// TODO: this is bad - all synchronization from ObjectRuntime.go is discarded here,
	// because the handle will be decremented immediately after this function returns,
	// and someone will be left holding onto a non-locked handle.
	handle := value.ffiObject.incrementPointer("*RuntimeIrHandle")
	defer value.ffiObject.decrementPointer()
	return handle
}

func (c FfiConverterRuntimeIrHandle) Write(writer io.Writer, value *RuntimeIrHandle) {
	writeUint64(writer, uint64(c.Lower(value)))
}

func LiftFromExternalRuntimeIrHandle(handle uint64) *RuntimeIrHandle {
	return FfiConverterRuntimeIrHandleINSTANCE.Lift(C.uint64_t(handle))
}

func LowerToExternalRuntimeIrHandle(value *RuntimeIrHandle) uint64 {
	return uint64(FfiConverterRuntimeIrHandleINSTANCE.Lower(value))
}

type FfiDestroyerRuntimeIrHandle struct {}

func (_ FfiDestroyerRuntimeIrHandle) Destroy(value *RuntimeIrHandle) {
		value.Destroy()
}



// Opaque handle around an on-chain `StateValue` enum. Callers obtain
// instances via [`field_at`] from a [`ContractStateHandle`].
type StateValueHandleInterface interface {
	AsCellAtoms() (AtomBuffer, error)
	AsCounterAtoms() (AtomBuffer, error)
	AsHistoricMerkleTreeSnapshot() (HistoricMerkleTreeSnapshot, error)
	AsListEntries() ([]AtomBuffer, error)
	AsMapEntries() ([]MapEntryAtoms, error)
	AsMerkleTreeSnapshot() (MerkleTreeSnapshot, error)
	AsSetEntries() ([]AtomBuffer, error)
	// Discriminant of the underlying `StateValue` — one of
	// `"Cell"` / `"Map"` / `"Array"` / `"BoundedMerkleTree"` /
	// `"Null"` / `"Other"`.
	Kind() string
}
// Opaque handle around an on-chain `StateValue` enum. Callers obtain
// instances via [`field_at`] from a [`ContractStateHandle`].
type StateValueHandle struct {
	ffiObject FfiObject
}




func (_self *StateValueHandle) AsCellAtoms() (AtomBuffer, error) {
	_pointer := _self.ffiObject.incrementPointer("*StateValueHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_statevaluehandle_as_cell_atoms(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue AtomBuffer
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterAtomBufferINSTANCE.Lift(_uniffiRV), nil
		}
}

func (_self *StateValueHandle) AsCounterAtoms() (AtomBuffer, error) {
	_pointer := _self.ffiObject.incrementPointer("*StateValueHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_statevaluehandle_as_counter_atoms(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue AtomBuffer
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterAtomBufferINSTANCE.Lift(_uniffiRV), nil
		}
}

func (_self *StateValueHandle) AsHistoricMerkleTreeSnapshot() (HistoricMerkleTreeSnapshot, error) {
	_pointer := _self.ffiObject.incrementPointer("*StateValueHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_statevaluehandle_as_historic_merkle_tree_snapshot(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue HistoricMerkleTreeSnapshot
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterHistoricMerkleTreeSnapshotINSTANCE.Lift(_uniffiRV), nil
		}
}

func (_self *StateValueHandle) AsListEntries() ([]AtomBuffer, error) {
	_pointer := _self.ffiObject.incrementPointer("*StateValueHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_statevaluehandle_as_list_entries(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []AtomBuffer
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterSequenceAtomBufferINSTANCE.Lift(_uniffiRV), nil
		}
}

func (_self *StateValueHandle) AsMapEntries() ([]MapEntryAtoms, error) {
	_pointer := _self.ffiObject.incrementPointer("*StateValueHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_statevaluehandle_as_map_entries(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []MapEntryAtoms
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterSequenceMapEntryAtomsINSTANCE.Lift(_uniffiRV), nil
		}
}

func (_self *StateValueHandle) AsMerkleTreeSnapshot() (MerkleTreeSnapshot, error) {
	_pointer := _self.ffiObject.incrementPointer("*StateValueHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_statevaluehandle_as_merkle_tree_snapshot(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue MerkleTreeSnapshot
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterMerkleTreeSnapshotINSTANCE.Lift(_uniffiRV), nil
		}
}

func (_self *StateValueHandle) AsSetEntries() ([]AtomBuffer, error) {
	_pointer := _self.ffiObject.incrementPointer("*StateValueHandle")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_statevaluehandle_as_set_entries(
		_pointer,_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []AtomBuffer
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterSequenceAtomBufferINSTANCE.Lift(_uniffiRV), nil
		}
}

// Discriminant of the underlying `StateValue` — one of
// `"Cell"` / `"Map"` / `"Array"` / `"BoundedMerkleTree"` /
// `"Null"` / `"Other"`.
func (_self *StateValueHandle) Kind() string {
	_pointer := _self.ffiObject.incrementPointer("*StateValueHandle")
	defer _self.ffiObject.decrementPointer()
	return FfiConverterStringINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_statevaluehandle_kind(
		_pointer,_uniffiStatus),
	}
	}))
}
func (object *StateValueHandle) Destroy() {
	runtime.SetFinalizer(object, nil)
	object.ffiObject.destroy()
}

type FfiConverterStateValueHandle struct {}

var FfiConverterStateValueHandleINSTANCE = FfiConverterStateValueHandle{}


func (c FfiConverterStateValueHandle) Lift(handle C.uint64_t) *StateValueHandle {
	result := &StateValueHandle {
		newFfiObject(
			handle,
			func(handle C.uint64_t, status *C.RustCallStatus) C.uint64_t {
				return C.uniffi_moonproof_runtime_ffi_fn_clone_statevaluehandle(handle, status)
			},
			func(handle C.uint64_t, status *C.RustCallStatus) {
				C.uniffi_moonproof_runtime_ffi_fn_free_statevaluehandle(handle, status)
			},
		),
	}
	runtime.SetFinalizer(result, (*StateValueHandle).Destroy)
	return result
}

func (c FfiConverterStateValueHandle) Read(reader io.Reader) *StateValueHandle {
	return c.Lift(C.uint64_t(readUint64(reader)))
}

func (c FfiConverterStateValueHandle) Lower(value *StateValueHandle) C.uint64_t {
	// TODO: this is bad - all synchronization from ObjectRuntime.go is discarded here,
	// because the handle will be decremented immediately after this function returns,
	// and someone will be left holding onto a non-locked handle.
	handle := value.ffiObject.incrementPointer("*StateValueHandle")
	defer value.ffiObject.decrementPointer()
	return handle
}

func (c FfiConverterStateValueHandle) Write(writer io.Writer, value *StateValueHandle) {
	writeUint64(writer, uint64(c.Lower(value)))
}

func LiftFromExternalStateValueHandle(handle uint64) *StateValueHandle {
	return FfiConverterStateValueHandleINSTANCE.Lift(C.uint64_t(handle))
}

func LowerToExternalStateValueHandle(value *StateValueHandle) uint64 {
	return uint64(FfiConverterStateValueHandleINSTANCE.Lower(value))
}

type FfiDestroyerStateValueHandle struct {}

func (_ FfiDestroyerStateValueHandle) Destroy(value *StateValueHandle) {
		value.Destroy()
}



// Host-side witness dispatcher.
//
// `Send + Sync` is load-bearing: the IR driver may invoke witnesses
// from worker threads. Implementations holding mutable host state
// must internally synchronise.
type Witnesses interface {
	// Invoke `witness_name` with the current `private_state` +
	// circuit-supplied `args`. Both arrive as typed
	// [`RuntimeValue`]; the host returns the observed value plus
	// the rotated private state in the same shape.
	Invoke(witnessName string, args RuntimeValue, privateState RuntimeValue) (WitnessInvocation, error)
}
// Host-side witness dispatcher.
//
// `Send + Sync` is load-bearing: the IR driver may invoke witnesses
// from worker threads. Implementations holding mutable host state
// must internally synchronise.
type WitnessesImpl struct {
	ffiObject FfiObject
}




// Invoke `witness_name` with the current `private_state` +
// circuit-supplied `args`. Both arrive as typed
// [`RuntimeValue`]; the host returns the observed value plus
// the rotated private state in the same shape.
func (_self *WitnessesImpl) Invoke(witnessName string, args RuntimeValue, privateState RuntimeValue) (WitnessInvocation, error) {
	_pointer := _self.ffiObject.incrementPointer("Witnesses")
	defer _self.ffiObject.decrementPointer()
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_method_witnesses_invoke(
		_pointer,FfiConverterStringINSTANCE.Lower(witnessName), FfiConverterRuntimeValueINSTANCE.Lower(args), FfiConverterRuntimeValueINSTANCE.Lower(privateState),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue WitnessInvocation
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterWitnessInvocationINSTANCE.Lift(_uniffiRV), nil
		}
}
func (object *WitnessesImpl) Destroy() {
	runtime.SetFinalizer(object, nil)
	object.ffiObject.destroy()
}

type FfiConverterWitnesses struct {
	handleMap *concurrentHandleMap[Witnesses]
	}

var FfiConverterWitnessesINSTANCE = FfiConverterWitnesses{
	handleMap: newConcurrentHandleMap[Witnesses](),
	}


func (c FfiConverterWitnesses) Lift(handle C.uint64_t) Witnesses {
	if uint64(handle) & 1 == 0 {
		// Rust-generated handle (even), construct a new object wrapping the handle
		result := &WitnessesImpl {
			newFfiObject(
				handle,
				func(handle C.uint64_t, status *C.RustCallStatus) C.uint64_t {
					return C.uniffi_moonproof_runtime_ffi_fn_clone_witnesses(handle, status)
				},
				func(handle C.uint64_t, status *C.RustCallStatus) {
					C.uniffi_moonproof_runtime_ffi_fn_free_witnesses(handle, status)
				},
			),
		}
		runtime.SetFinalizer(result, (*WitnessesImpl).Destroy)
		return result
	} else {
		// Go-generated handle (odd), retrieve from the handle map
		val, ok := c.handleMap.tryGet(uint64(handle))
		if !ok {
			panic(fmt.Errorf("no callback in handle map: %d", handle))
		}
		c.handleMap.remove(uint64(handle))
		return val
	}
}

func (c FfiConverterWitnesses) Read(reader io.Reader) Witnesses {
	return c.Lift(C.uint64_t(readUint64(reader)))
}

func (c FfiConverterWitnesses) Lower(value Witnesses) C.uint64_t {
	// TODO: this is bad - all synchronization from ObjectRuntime.go is discarded here,
	// because the handle will be decremented immediately after this function returns,
	// and someone will be left holding onto a non-locked handle.
	if val, ok := value.(*WitnessesImpl); ok {
		// Rust-backed object, clone the handle
		handle := val.ffiObject.incrementPointer("Witnesses")
		defer val.ffiObject.decrementPointer()
		return handle
	} else {
		// Go-backed object, insert into handle map
		return C.uint64_t(c.handleMap.insert(value))
	}
}

func (c FfiConverterWitnesses) Write(writer io.Writer, value Witnesses) {
	writeUint64(writer, uint64(c.Lower(value)))
}

func LiftFromExternalWitnesses(handle uint64) Witnesses {
	return FfiConverterWitnessesINSTANCE.Lift(C.uint64_t(handle))
}

func LowerToExternalWitnesses(value Witnesses) uint64 {
	return uint64(FfiConverterWitnessesINSTANCE.Lower(value))
}

type FfiDestroyerWitnesses struct {}

func (_ FfiDestroyerWitnesses) Destroy(value Witnesses) {
	if val, ok := value.(*WitnessesImpl); ok {
		val.Destroy()
	}
}

type uniffiCallbackResult C.int8_t

const (
	uniffiIdxCallbackFree               uniffiCallbackResult = 0
	uniffiCallbackResultSuccess         uniffiCallbackResult = 0
	uniffiCallbackResultError           uniffiCallbackResult = 1
	uniffiCallbackUnexpectedResultError uniffiCallbackResult = 2
	uniffiCallbackCancelled             uniffiCallbackResult = 3
)


type concurrentHandleMap[T any] struct {
	handles       map[uint64]T
	currentHandle uint64
	lock          sync.RWMutex
}

func newConcurrentHandleMap[T any]() *concurrentHandleMap[T] {
	return &concurrentHandleMap[T]{
		handles:  map[uint64]T{},
		currentHandle: 1,
	}
}

func (cm *concurrentHandleMap[T]) insert(obj T) uint64 {
	cm.lock.Lock()
	defer cm.lock.Unlock()

	handle := cm.currentHandle
	cm.currentHandle = cm.currentHandle + 2
	cm.handles[handle] = obj
	return handle
}

func (cm *concurrentHandleMap[T]) remove(handle uint64) {
	cm.lock.Lock()
	defer cm.lock.Unlock()

	delete(cm.handles, handle)
}

func (cm *concurrentHandleMap[T]) tryGet(handle uint64) (T, bool) {
	cm.lock.RLock()
	defer cm.lock.RUnlock()

	val, ok := cm.handles[handle]
	return val, ok
}

//export moonproof_runtime_ffi_witnesses_cgo_dispatchCallbackInterfaceWitnessesMethod0
func moonproof_runtime_ffi_witnesses_cgo_dispatchCallbackInterfaceWitnessesMethod0(uniffiHandle C.uint64_t,witnessName C.RustBuffer,args C.RustBuffer,privateState C.RustBuffer,uniffiOutReturn *C.RustBuffer,callStatus *C.RustCallStatus,) {
	handle := uint64(uniffiHandle)
	uniffiObj, ok := FfiConverterWitnessesINSTANCE.handleMap.tryGet(handle)
	if !ok {
		panic(fmt.Errorf("no callback in handle map: %d", handle))
	}
	
	

	 res, err :=
    uniffiObj.Invoke(
        FfiConverterStringINSTANCE.Lift(GoRustBuffer {
		inner: witnessName,
	}),
        FfiConverterRuntimeValueINSTANCE.Lift(GoRustBuffer {
		inner: args,
	}),
        FfiConverterRuntimeValueINSTANCE.Lift(GoRustBuffer {
		inner: privateState,
	}),
    )
	
    
	if err != nil {
		var actualError *RuntimeError
		if errors.As(err, &actualError) {
			*callStatus = C.RustCallStatus {
				code: C.int8_t(uniffiCallbackResultError),
				errorBuf: FfiConverterRuntimeErrorINSTANCE.Lower(actualError),
			}
		} else {
			*callStatus = C.RustCallStatus {
				code: C.int8_t(uniffiCallbackUnexpectedResultError),
			}
		}
		return
	}


	*uniffiOutReturn = FfiConverterWitnessInvocationINSTANCE.Lower(res)
}

var UniffiVTableCallbackInterfaceWitnessesINSTANCE = C.UniffiVTableCallbackInterfaceWitnesses {
	uniffiFree: (C.UniffiCallbackInterfaceFree)(C.moonproof_runtime_ffi_witnesses_cgo_dispatchCallbackInterfaceWitnessesFree),
	uniffiClone: (C.UniffiCallbackInterfaceClone)(C.moonproof_runtime_ffi_witnesses_cgo_dispatchCallbackInterfaceWitnessesClone),
	invoke: (C.UniffiCallbackInterfaceWitnessesMethod0)(C.moonproof_runtime_ffi_witnesses_cgo_dispatchCallbackInterfaceWitnessesMethod0),
}

//export moonproof_runtime_ffi_witnesses_cgo_dispatchCallbackInterfaceWitnessesFree
func moonproof_runtime_ffi_witnesses_cgo_dispatchCallbackInterfaceWitnessesFree(handle C.uint64_t) {
	FfiConverterWitnessesINSTANCE.handleMap.remove(uint64(handle))
}

//export moonproof_runtime_ffi_witnesses_cgo_dispatchCallbackInterfaceWitnessesClone
func moonproof_runtime_ffi_witnesses_cgo_dispatchCallbackInterfaceWitnessesClone(handle C.uint64_t) C.uint64_t {
	val, ok := FfiConverterWitnessesINSTANCE.handleMap.tryGet(uint64(handle))
	if !ok {
		panic(fmt.Errorf("no callback in handle map: %d", handle))
	}
	return C.uint64_t(FfiConverterWitnessesINSTANCE.handleMap.insert(val))
}

func (c FfiConverterWitnesses) register() {
	C.uniffi_moonproof_runtime_ffi_fn_init_callback_vtable_witnesses(&UniffiVTableCallbackInterfaceWitnessesINSTANCE)
}


// One typed argument — name + JSON-encoded type descriptor.
type ArgumentSignature struct {
	Name string
	TypeJson string
}

func (r *ArgumentSignature) Destroy() {
		FfiDestroyerString{}.Destroy(r.Name);
		FfiDestroyerString{}.Destroy(r.TypeJson);
}

type FfiConverterArgumentSignature struct {}

var FfiConverterArgumentSignatureINSTANCE = FfiConverterArgumentSignature{}

func (c FfiConverterArgumentSignature) Lift(rb RustBufferI) ArgumentSignature {
	return LiftFromRustBuffer[ArgumentSignature](c, rb)
}

func (c FfiConverterArgumentSignature) Read(reader io.Reader) ArgumentSignature {
	return ArgumentSignature {
			FfiConverterStringINSTANCE.Read(reader),
			FfiConverterStringINSTANCE.Read(reader),
	}
}

func (c FfiConverterArgumentSignature) Lower(value ArgumentSignature) C.RustBuffer {
	return LowerIntoRustBuffer[ArgumentSignature](c, value)
}

func (c FfiConverterArgumentSignature) LowerExternal(value ArgumentSignature) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[ArgumentSignature](c, value))
}

func (c FfiConverterArgumentSignature) Write(writer io.Writer, value ArgumentSignature) {
		FfiConverterStringINSTANCE.Write(writer, value.Name);
		FfiConverterStringINSTANCE.Write(writer, value.TypeJson);
}

type FfiDestroyerArgumentSignature struct {}

func (_ FfiDestroyerArgumentSignature) Destroy(value ArgumentSignature) {
	value.Destroy()
}

// Sequence of [`midnight_base_crypto::fab::ValueAtom`] values surfaced
// to hosts as one `Vec<u8>` per atom. Empty buffer = canonical `Null`
// representation in inlined positions.
type AtomBuffer struct {
	Atoms [][]byte
}

func (r *AtomBuffer) Destroy() {
		FfiDestroyerSequenceBytes{}.Destroy(r.Atoms);
}

type FfiConverterAtomBuffer struct {}

var FfiConverterAtomBufferINSTANCE = FfiConverterAtomBuffer{}

func (c FfiConverterAtomBuffer) Lift(rb RustBufferI) AtomBuffer {
	return LiftFromRustBuffer[AtomBuffer](c, rb)
}

func (c FfiConverterAtomBuffer) Read(reader io.Reader) AtomBuffer {
	return AtomBuffer {
			FfiConverterSequenceBytesINSTANCE.Read(reader),
	}
}

func (c FfiConverterAtomBuffer) Lower(value AtomBuffer) C.RustBuffer {
	return LowerIntoRustBuffer[AtomBuffer](c, value)
}

func (c FfiConverterAtomBuffer) LowerExternal(value AtomBuffer) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[AtomBuffer](c, value))
}

func (c FfiConverterAtomBuffer) Write(writer io.Writer, value AtomBuffer) {
		FfiConverterSequenceBytesINSTANCE.Write(writer, value.Atoms);
}

type FfiDestroyerAtomBuffer struct {}

func (_ FfiDestroyerAtomBuffer) Destroy(value AtomBuffer) {
	value.Destroy()
}

type BlockHash struct {
	Value string
}

func (r *BlockHash) Destroy() {
		FfiDestroyerString{}.Destroy(r.Value);
}

type FfiConverterBlockHash struct {}

var FfiConverterBlockHashINSTANCE = FfiConverterBlockHash{}

func (c FfiConverterBlockHash) Lift(rb RustBufferI) BlockHash {
	return LiftFromRustBuffer[BlockHash](c, rb)
}

func (c FfiConverterBlockHash) Read(reader io.Reader) BlockHash {
	return BlockHash {
			FfiConverterStringINSTANCE.Read(reader),
	}
}

func (c FfiConverterBlockHash) Lower(value BlockHash) C.RustBuffer {
	return LowerIntoRustBuffer[BlockHash](c, value)
}

func (c FfiConverterBlockHash) LowerExternal(value BlockHash) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[BlockHash](c, value))
}

func (c FfiConverterBlockHash) Write(writer io.Writer, value BlockHash) {
		FfiConverterStringINSTANCE.Write(writer, value.Value);
}

type FfiDestroyerBlockHash struct {}

func (_ FfiDestroyerBlockHash) Destroy(value BlockHash) {
	value.Destroy()
}

// Fields needed to run a circuit off-chain.
type CircuitCallContextRecord struct {
	ContractAddressBytes []byte
	PrivateState RuntimeValue
	CoinPublicKeyBytes []byte
	CurrentTimeSecs int64
	// Optional tagged-serialized `LedgerParameters`. `None` selects
	// `INITIAL_PARAMETERS`.
	LedgerParametersBytes *[]byte
}

func (r *CircuitCallContextRecord) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.ContractAddressBytes);
		FfiDestroyerRuntimeValue{}.Destroy(r.PrivateState);
		FfiDestroyerBytes{}.Destroy(r.CoinPublicKeyBytes);
		FfiDestroyerInt64{}.Destroy(r.CurrentTimeSecs);
		FfiDestroyerOptionalBytes{}.Destroy(r.LedgerParametersBytes);
}

type FfiConverterCircuitCallContextRecord struct {}

var FfiConverterCircuitCallContextRecordINSTANCE = FfiConverterCircuitCallContextRecord{}

func (c FfiConverterCircuitCallContextRecord) Lift(rb RustBufferI) CircuitCallContextRecord {
	return LiftFromRustBuffer[CircuitCallContextRecord](c, rb)
}

func (c FfiConverterCircuitCallContextRecord) Read(reader io.Reader) CircuitCallContextRecord {
	return CircuitCallContextRecord {
			FfiConverterBytesINSTANCE.Read(reader),
			FfiConverterRuntimeValueINSTANCE.Read(reader),
			FfiConverterBytesINSTANCE.Read(reader),
			FfiConverterInt64INSTANCE.Read(reader),
			FfiConverterOptionalBytesINSTANCE.Read(reader),
	}
}

func (c FfiConverterCircuitCallContextRecord) Lower(value CircuitCallContextRecord) C.RustBuffer {
	return LowerIntoRustBuffer[CircuitCallContextRecord](c, value)
}

func (c FfiConverterCircuitCallContextRecord) LowerExternal(value CircuitCallContextRecord) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[CircuitCallContextRecord](c, value))
}

func (c FfiConverterCircuitCallContextRecord) Write(writer io.Writer, value CircuitCallContextRecord) {
		FfiConverterBytesINSTANCE.Write(writer, value.ContractAddressBytes);
		FfiConverterRuntimeValueINSTANCE.Write(writer, value.PrivateState);
		FfiConverterBytesINSTANCE.Write(writer, value.CoinPublicKeyBytes);
		FfiConverterInt64INSTANCE.Write(writer, value.CurrentTimeSecs);
		FfiConverterOptionalBytesINSTANCE.Write(writer, value.LedgerParametersBytes);
}

type FfiDestroyerCircuitCallContextRecord struct {}

func (_ FfiDestroyerCircuitCallContextRecord) Destroy(value CircuitCallContextRecord) {
	value.Destroy()
}

type CircuitId struct {
	Value string
}

func (r *CircuitId) Destroy() {
		FfiDestroyerString{}.Destroy(r.Value);
}

type FfiConverterCircuitId struct {}

var FfiConverterCircuitIdINSTANCE = FfiConverterCircuitId{}

func (c FfiConverterCircuitId) Lift(rb RustBufferI) CircuitId {
	return LiftFromRustBuffer[CircuitId](c, rb)
}

func (c FfiConverterCircuitId) Read(reader io.Reader) CircuitId {
	return CircuitId {
			FfiConverterStringINSTANCE.Read(reader),
	}
}

func (c FfiConverterCircuitId) Lower(value CircuitId) C.RustBuffer {
	return LowerIntoRustBuffer[CircuitId](c, value)
}

func (c FfiConverterCircuitId) LowerExternal(value CircuitId) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[CircuitId](c, value))
}

func (c FfiConverterCircuitId) Write(writer io.Writer, value CircuitId) {
		FfiConverterStringINSTANCE.Write(writer, value.Value);
}

type FfiDestroyerCircuitId struct {}

func (_ FfiDestroyerCircuitId) Destroy(value CircuitId) {
	value.Destroy()
}

// Signature for one provable / pure circuit.
type CircuitSignature struct {
	Name string
	InternalName string
	Exported bool
	Pure bool
	Proof bool
	Arguments []ArgumentSignature
	ResultTypeJson string
}

func (r *CircuitSignature) Destroy() {
		FfiDestroyerString{}.Destroy(r.Name);
		FfiDestroyerString{}.Destroy(r.InternalName);
		FfiDestroyerBool{}.Destroy(r.Exported);
		FfiDestroyerBool{}.Destroy(r.Pure);
		FfiDestroyerBool{}.Destroy(r.Proof);
		FfiDestroyerSequenceArgumentSignature{}.Destroy(r.Arguments);
		FfiDestroyerString{}.Destroy(r.ResultTypeJson);
}

type FfiConverterCircuitSignature struct {}

var FfiConverterCircuitSignatureINSTANCE = FfiConverterCircuitSignature{}

func (c FfiConverterCircuitSignature) Lift(rb RustBufferI) CircuitSignature {
	return LiftFromRustBuffer[CircuitSignature](c, rb)
}

func (c FfiConverterCircuitSignature) Read(reader io.Reader) CircuitSignature {
	return CircuitSignature {
			FfiConverterStringINSTANCE.Read(reader),
			FfiConverterStringINSTANCE.Read(reader),
			FfiConverterBoolINSTANCE.Read(reader),
			FfiConverterBoolINSTANCE.Read(reader),
			FfiConverterBoolINSTANCE.Read(reader),
			FfiConverterSequenceArgumentSignatureINSTANCE.Read(reader),
			FfiConverterStringINSTANCE.Read(reader),
	}
}

func (c FfiConverterCircuitSignature) Lower(value CircuitSignature) C.RustBuffer {
	return LowerIntoRustBuffer[CircuitSignature](c, value)
}

func (c FfiConverterCircuitSignature) LowerExternal(value CircuitSignature) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[CircuitSignature](c, value))
}

func (c FfiConverterCircuitSignature) Write(writer io.Writer, value CircuitSignature) {
		FfiConverterStringINSTANCE.Write(writer, value.Name);
		FfiConverterStringINSTANCE.Write(writer, value.InternalName);
		FfiConverterBoolINSTANCE.Write(writer, value.Exported);
		FfiConverterBoolINSTANCE.Write(writer, value.Pure);
		FfiConverterBoolINSTANCE.Write(writer, value.Proof);
		FfiConverterSequenceArgumentSignatureINSTANCE.Write(writer, value.Arguments);
		FfiConverterStringINSTANCE.Write(writer, value.ResultTypeJson);
}

type FfiDestroyerCircuitSignature struct {}

func (_ FfiDestroyerCircuitSignature) Destroy(value CircuitSignature) {
	value.Destroy()
}

type CoinPublicKey struct {
	Bytes []byte
}

func (r *CoinPublicKey) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.Bytes);
}

type FfiConverterCoinPublicKey struct {}

var FfiConverterCoinPublicKeyINSTANCE = FfiConverterCoinPublicKey{}

func (c FfiConverterCoinPublicKey) Lift(rb RustBufferI) CoinPublicKey {
	return LiftFromRustBuffer[CoinPublicKey](c, rb)
}

func (c FfiConverterCoinPublicKey) Read(reader io.Reader) CoinPublicKey {
	return CoinPublicKey {
			FfiConverterBytesINSTANCE.Read(reader),
	}
}

func (c FfiConverterCoinPublicKey) Lower(value CoinPublicKey) C.RustBuffer {
	return LowerIntoRustBuffer[CoinPublicKey](c, value)
}

func (c FfiConverterCoinPublicKey) LowerExternal(value CoinPublicKey) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[CoinPublicKey](c, value))
}

func (c FfiConverterCoinPublicKey) Write(writer io.Writer, value CoinPublicKey) {
		FfiConverterBytesINSTANCE.Write(writer, value.Bytes);
}

type FfiDestroyerCoinPublicKey struct {}

func (_ FfiDestroyerCoinPublicKey) Destroy(value CoinPublicKey) {
	value.Destroy()
}

// Contract-address wrapper — the descriptor-projection shape; distinct
// from [`midnight_coin_structure::contract::ContractAddress`].
type CompactContractAddress struct {
	Bytes []byte
}

func (r *CompactContractAddress) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.Bytes);
}

type FfiConverterCompactContractAddress struct {}

var FfiConverterCompactContractAddressINSTANCE = FfiConverterCompactContractAddress{}

func (c FfiConverterCompactContractAddress) Lift(rb RustBufferI) CompactContractAddress {
	return LiftFromRustBuffer[CompactContractAddress](c, rb)
}

func (c FfiConverterCompactContractAddress) Read(reader io.Reader) CompactContractAddress {
	return CompactContractAddress {
			FfiConverterBytesINSTANCE.Read(reader),
	}
}

func (c FfiConverterCompactContractAddress) Lower(value CompactContractAddress) C.RustBuffer {
	return LowerIntoRustBuffer[CompactContractAddress](c, value)
}

func (c FfiConverterCompactContractAddress) LowerExternal(value CompactContractAddress) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[CompactContractAddress](c, value))
}

func (c FfiConverterCompactContractAddress) Write(writer io.Writer, value CompactContractAddress) {
		FfiConverterBytesINSTANCE.Write(writer, value.Bytes);
}

type FfiDestroyerCompactContractAddress struct {}

func (_ FfiDestroyerCompactContractAddress) Destroy(value CompactContractAddress) {
	value.Destroy()
}

// Recipient of a coin produced by a circuit.
type CompactRecipient struct {
	IsLeft bool
	Left CompactZswapCoinPublicKey
	Right CompactContractAddress
}

func (r *CompactRecipient) Destroy() {
		FfiDestroyerBool{}.Destroy(r.IsLeft);
		FfiDestroyerCompactZswapCoinPublicKey{}.Destroy(r.Left);
		FfiDestroyerCompactContractAddress{}.Destroy(r.Right);
}

type FfiConverterCompactRecipient struct {}

var FfiConverterCompactRecipientINSTANCE = FfiConverterCompactRecipient{}

func (c FfiConverterCompactRecipient) Lift(rb RustBufferI) CompactRecipient {
	return LiftFromRustBuffer[CompactRecipient](c, rb)
}

func (c FfiConverterCompactRecipient) Read(reader io.Reader) CompactRecipient {
	return CompactRecipient {
			FfiConverterBoolINSTANCE.Read(reader),
			FfiConverterCompactZswapCoinPublicKeyINSTANCE.Read(reader),
			FfiConverterCompactContractAddressINSTANCE.Read(reader),
	}
}

func (c FfiConverterCompactRecipient) Lower(value CompactRecipient) C.RustBuffer {
	return LowerIntoRustBuffer[CompactRecipient](c, value)
}

func (c FfiConverterCompactRecipient) LowerExternal(value CompactRecipient) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[CompactRecipient](c, value))
}

func (c FfiConverterCompactRecipient) Write(writer io.Writer, value CompactRecipient) {
		FfiConverterBoolINSTANCE.Write(writer, value.IsLeft);
		FfiConverterCompactZswapCoinPublicKeyINSTANCE.Write(writer, value.Left);
		FfiConverterCompactContractAddressINSTANCE.Write(writer, value.Right);
}

type FfiDestroyerCompactRecipient struct {}

func (_ FfiDestroyerCompactRecipient) Destroy(value CompactRecipient) {
	value.Destroy()
}

// Shielded coin descriptor. `value` is the on-chain `u128` rendered
// as a decimal string — UniFFI bindings have no native 128-bit
// integer type.
type CompactShieldedCoinInfo struct {
	Nonce []byte
	Color []byte
	Value string
}

func (r *CompactShieldedCoinInfo) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.Nonce);
		FfiDestroyerBytes{}.Destroy(r.Color);
		FfiDestroyerString{}.Destroy(r.Value);
}

type FfiConverterCompactShieldedCoinInfo struct {}

var FfiConverterCompactShieldedCoinInfoINSTANCE = FfiConverterCompactShieldedCoinInfo{}

func (c FfiConverterCompactShieldedCoinInfo) Lift(rb RustBufferI) CompactShieldedCoinInfo {
	return LiftFromRustBuffer[CompactShieldedCoinInfo](c, rb)
}

func (c FfiConverterCompactShieldedCoinInfo) Read(reader io.Reader) CompactShieldedCoinInfo {
	return CompactShieldedCoinInfo {
			FfiConverterBytesINSTANCE.Read(reader),
			FfiConverterBytesINSTANCE.Read(reader),
			FfiConverterStringINSTANCE.Read(reader),
	}
}

func (c FfiConverterCompactShieldedCoinInfo) Lower(value CompactShieldedCoinInfo) C.RustBuffer {
	return LowerIntoRustBuffer[CompactShieldedCoinInfo](c, value)
}

func (c FfiConverterCompactShieldedCoinInfo) LowerExternal(value CompactShieldedCoinInfo) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[CompactShieldedCoinInfo](c, value))
}

func (c FfiConverterCompactShieldedCoinInfo) Write(writer io.Writer, value CompactShieldedCoinInfo) {
		FfiConverterBytesINSTANCE.Write(writer, value.Nonce);
		FfiConverterBytesINSTANCE.Write(writer, value.Color);
		FfiConverterStringINSTANCE.Write(writer, value.Value);
}

type FfiDestroyerCompactShieldedCoinInfo struct {}

func (_ FfiDestroyerCompactShieldedCoinInfo) Destroy(value CompactShieldedCoinInfo) {
	value.Destroy()
}

// Shielded-coin recipient.
type CompactShieldedCoinRecipient struct {
	IsLeft bool
	Left CompactZswapCoinPublicKey
	Right CompactContractAddress
}

func (r *CompactShieldedCoinRecipient) Destroy() {
		FfiDestroyerBool{}.Destroy(r.IsLeft);
		FfiDestroyerCompactZswapCoinPublicKey{}.Destroy(r.Left);
		FfiDestroyerCompactContractAddress{}.Destroy(r.Right);
}

type FfiConverterCompactShieldedCoinRecipient struct {}

var FfiConverterCompactShieldedCoinRecipientINSTANCE = FfiConverterCompactShieldedCoinRecipient{}

func (c FfiConverterCompactShieldedCoinRecipient) Lift(rb RustBufferI) CompactShieldedCoinRecipient {
	return LiftFromRustBuffer[CompactShieldedCoinRecipient](c, rb)
}

func (c FfiConverterCompactShieldedCoinRecipient) Read(reader io.Reader) CompactShieldedCoinRecipient {
	return CompactShieldedCoinRecipient {
			FfiConverterBoolINSTANCE.Read(reader),
			FfiConverterCompactZswapCoinPublicKeyINSTANCE.Read(reader),
			FfiConverterCompactContractAddressINSTANCE.Read(reader),
	}
}

func (c FfiConverterCompactShieldedCoinRecipient) Lower(value CompactShieldedCoinRecipient) C.RustBuffer {
	return LowerIntoRustBuffer[CompactShieldedCoinRecipient](c, value)
}

func (c FfiConverterCompactShieldedCoinRecipient) LowerExternal(value CompactShieldedCoinRecipient) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[CompactShieldedCoinRecipient](c, value))
}

func (c FfiConverterCompactShieldedCoinRecipient) Write(writer io.Writer, value CompactShieldedCoinRecipient) {
		FfiConverterBoolINSTANCE.Write(writer, value.IsLeft);
		FfiConverterCompactZswapCoinPublicKeyINSTANCE.Write(writer, value.Left);
		FfiConverterCompactContractAddressINSTANCE.Write(writer, value.Right);
}

type FfiDestroyerCompactShieldedCoinRecipient struct {}

func (_ FfiDestroyerCompactShieldedCoinRecipient) Destroy(value CompactShieldedCoinRecipient) {
	value.Destroy()
}

// Coin public-key wrapper (32 bytes).
type CompactZswapCoinPublicKey struct {
	Bytes []byte
}

func (r *CompactZswapCoinPublicKey) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.Bytes);
}

type FfiConverterCompactZswapCoinPublicKey struct {}

var FfiConverterCompactZswapCoinPublicKeyINSTANCE = FfiConverterCompactZswapCoinPublicKey{}

func (c FfiConverterCompactZswapCoinPublicKey) Lift(rb RustBufferI) CompactZswapCoinPublicKey {
	return LiftFromRustBuffer[CompactZswapCoinPublicKey](c, rb)
}

func (c FfiConverterCompactZswapCoinPublicKey) Read(reader io.Reader) CompactZswapCoinPublicKey {
	return CompactZswapCoinPublicKey {
			FfiConverterBytesINSTANCE.Read(reader),
	}
}

func (c FfiConverterCompactZswapCoinPublicKey) Lower(value CompactZswapCoinPublicKey) C.RustBuffer {
	return LowerIntoRustBuffer[CompactZswapCoinPublicKey](c, value)
}

func (c FfiConverterCompactZswapCoinPublicKey) LowerExternal(value CompactZswapCoinPublicKey) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[CompactZswapCoinPublicKey](c, value))
}

func (c FfiConverterCompactZswapCoinPublicKey) Write(writer io.Writer, value CompactZswapCoinPublicKey) {
		FfiConverterBytesINSTANCE.Write(writer, value.Bytes);
}

type FfiDestroyerCompactZswapCoinPublicKey struct {}

func (_ FfiDestroyerCompactZswapCoinPublicKey) Destroy(value CompactZswapCoinPublicKey) {
	value.Destroy()
}

// Compact-runtime-side zswap local state.
type CompactZswapLocalState struct {
	CoinPublicKeyBytes []byte
	CurrentIndex uint64
	InputsBytes [][]byte
	Outputs []CompactZswapOutput
}

func (r *CompactZswapLocalState) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.CoinPublicKeyBytes);
		FfiDestroyerUint64{}.Destroy(r.CurrentIndex);
		FfiDestroyerSequenceBytes{}.Destroy(r.InputsBytes);
		FfiDestroyerSequenceCompactZswapOutput{}.Destroy(r.Outputs);
}

type FfiConverterCompactZswapLocalState struct {}

var FfiConverterCompactZswapLocalStateINSTANCE = FfiConverterCompactZswapLocalState{}

func (c FfiConverterCompactZswapLocalState) Lift(rb RustBufferI) CompactZswapLocalState {
	return LiftFromRustBuffer[CompactZswapLocalState](c, rb)
}

func (c FfiConverterCompactZswapLocalState) Read(reader io.Reader) CompactZswapLocalState {
	return CompactZswapLocalState {
			FfiConverterBytesINSTANCE.Read(reader),
			FfiConverterUint64INSTANCE.Read(reader),
			FfiConverterSequenceBytesINSTANCE.Read(reader),
			FfiConverterSequenceCompactZswapOutputINSTANCE.Read(reader),
	}
}

func (c FfiConverterCompactZswapLocalState) Lower(value CompactZswapLocalState) C.RustBuffer {
	return LowerIntoRustBuffer[CompactZswapLocalState](c, value)
}

func (c FfiConverterCompactZswapLocalState) LowerExternal(value CompactZswapLocalState) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[CompactZswapLocalState](c, value))
}

func (c FfiConverterCompactZswapLocalState) Write(writer io.Writer, value CompactZswapLocalState) {
		FfiConverterBytesINSTANCE.Write(writer, value.CoinPublicKeyBytes);
		FfiConverterUint64INSTANCE.Write(writer, value.CurrentIndex);
		FfiConverterSequenceBytesINSTANCE.Write(writer, value.InputsBytes);
		FfiConverterSequenceCompactZswapOutputINSTANCE.Write(writer, value.Outputs);
}

type FfiDestroyerCompactZswapLocalState struct {}

func (_ FfiDestroyerCompactZswapLocalState) Destroy(value CompactZswapLocalState) {
	value.Destroy()
}

// One output a circuit emitted — coin info + recipient pair as
// tagged-serialize bytes.
type CompactZswapOutput struct {
	CoinInfoBytes []byte
	RecipientBytes []byte
}

func (r *CompactZswapOutput) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.CoinInfoBytes);
		FfiDestroyerBytes{}.Destroy(r.RecipientBytes);
}

type FfiConverterCompactZswapOutput struct {}

var FfiConverterCompactZswapOutputINSTANCE = FfiConverterCompactZswapOutput{}

func (c FfiConverterCompactZswapOutput) Lift(rb RustBufferI) CompactZswapOutput {
	return LiftFromRustBuffer[CompactZswapOutput](c, rb)
}

func (c FfiConverterCompactZswapOutput) Read(reader io.Reader) CompactZswapOutput {
	return CompactZswapOutput {
			FfiConverterBytesINSTANCE.Read(reader),
			FfiConverterBytesINSTANCE.Read(reader),
	}
}

func (c FfiConverterCompactZswapOutput) Lower(value CompactZswapOutput) C.RustBuffer {
	return LowerIntoRustBuffer[CompactZswapOutput](c, value)
}

func (c FfiConverterCompactZswapOutput) LowerExternal(value CompactZswapOutput) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[CompactZswapOutput](c, value))
}

func (c FfiConverterCompactZswapOutput) Write(writer io.Writer, value CompactZswapOutput) {
		FfiConverterBytesINSTANCE.Write(writer, value.CoinInfoBytes);
		FfiConverterBytesINSTANCE.Write(writer, value.RecipientBytes);
}

type FfiDestroyerCompactZswapOutput struct {}

func (_ FfiDestroyerCompactZswapOutput) Destroy(value CompactZswapOutput) {
	value.Destroy()
}

// Fields needed to run a contract's constructor off-chain. Signing
// key is optional — when not provided, the executable uses a random
// key.
type ConstructorContextRecord struct {
	InitialPrivateState RuntimeValue
	CoinPublicKeyBytes []byte
	SigningKeyBytes *[]byte
}

func (r *ConstructorContextRecord) Destroy() {
		FfiDestroyerRuntimeValue{}.Destroy(r.InitialPrivateState);
		FfiDestroyerBytes{}.Destroy(r.CoinPublicKeyBytes);
		FfiDestroyerOptionalBytes{}.Destroy(r.SigningKeyBytes);
}

type FfiConverterConstructorContextRecord struct {}

var FfiConverterConstructorContextRecordINSTANCE = FfiConverterConstructorContextRecord{}

func (c FfiConverterConstructorContextRecord) Lift(rb RustBufferI) ConstructorContextRecord {
	return LiftFromRustBuffer[ConstructorContextRecord](c, rb)
}

func (c FfiConverterConstructorContextRecord) Read(reader io.Reader) ConstructorContextRecord {
	return ConstructorContextRecord {
			FfiConverterRuntimeValueINSTANCE.Read(reader),
			FfiConverterBytesINSTANCE.Read(reader),
			FfiConverterOptionalBytesINSTANCE.Read(reader),
	}
}

func (c FfiConverterConstructorContextRecord) Lower(value ConstructorContextRecord) C.RustBuffer {
	return LowerIntoRustBuffer[ConstructorContextRecord](c, value)
}

func (c FfiConverterConstructorContextRecord) LowerExternal(value ConstructorContextRecord) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[ConstructorContextRecord](c, value))
}

func (c FfiConverterConstructorContextRecord) Write(writer io.Writer, value ConstructorContextRecord) {
		FfiConverterRuntimeValueINSTANCE.Write(writer, value.InitialPrivateState);
		FfiConverterBytesINSTANCE.Write(writer, value.CoinPublicKeyBytes);
		FfiConverterOptionalBytesINSTANCE.Write(writer, value.SigningKeyBytes);
}

type FfiDestroyerConstructorContextRecord struct {}

func (_ FfiDestroyerConstructorContextRecord) Destroy(value ConstructorContextRecord) {
	value.Destroy()
}

// Top-level metadata block from the IR header.
type ContractMetadata struct {
	SchemaVersion uint32
	CompilerVersion string
	LanguageVersion string
	RuntimeVersion string
	CircuitCount uint64
	WitnessCount uint64
	NativeCount uint64
	LedgerFieldCount uint64
	DescriptorCount uint64
	ExternalContractCount uint64
	PureCircuitCount uint64
}

func (r *ContractMetadata) Destroy() {
		FfiDestroyerUint32{}.Destroy(r.SchemaVersion);
		FfiDestroyerString{}.Destroy(r.CompilerVersion);
		FfiDestroyerString{}.Destroy(r.LanguageVersion);
		FfiDestroyerString{}.Destroy(r.RuntimeVersion);
		FfiDestroyerUint64{}.Destroy(r.CircuitCount);
		FfiDestroyerUint64{}.Destroy(r.WitnessCount);
		FfiDestroyerUint64{}.Destroy(r.NativeCount);
		FfiDestroyerUint64{}.Destroy(r.LedgerFieldCount);
		FfiDestroyerUint64{}.Destroy(r.DescriptorCount);
		FfiDestroyerUint64{}.Destroy(r.ExternalContractCount);
		FfiDestroyerUint64{}.Destroy(r.PureCircuitCount);
}

type FfiConverterContractMetadata struct {}

var FfiConverterContractMetadataINSTANCE = FfiConverterContractMetadata{}

func (c FfiConverterContractMetadata) Lift(rb RustBufferI) ContractMetadata {
	return LiftFromRustBuffer[ContractMetadata](c, rb)
}

func (c FfiConverterContractMetadata) Read(reader io.Reader) ContractMetadata {
	return ContractMetadata {
			FfiConverterUint32INSTANCE.Read(reader),
			FfiConverterStringINSTANCE.Read(reader),
			FfiConverterStringINSTANCE.Read(reader),
			FfiConverterStringINSTANCE.Read(reader),
			FfiConverterUint64INSTANCE.Read(reader),
			FfiConverterUint64INSTANCE.Read(reader),
			FfiConverterUint64INSTANCE.Read(reader),
			FfiConverterUint64INSTANCE.Read(reader),
			FfiConverterUint64INSTANCE.Read(reader),
			FfiConverterUint64INSTANCE.Read(reader),
			FfiConverterUint64INSTANCE.Read(reader),
	}
}

func (c FfiConverterContractMetadata) Lower(value ContractMetadata) C.RustBuffer {
	return LowerIntoRustBuffer[ContractMetadata](c, value)
}

func (c FfiConverterContractMetadata) LowerExternal(value ContractMetadata) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[ContractMetadata](c, value))
}

func (c FfiConverterContractMetadata) Write(writer io.Writer, value ContractMetadata) {
		FfiConverterUint32INSTANCE.Write(writer, value.SchemaVersion);
		FfiConverterStringINSTANCE.Write(writer, value.CompilerVersion);
		FfiConverterStringINSTANCE.Write(writer, value.LanguageVersion);
		FfiConverterStringINSTANCE.Write(writer, value.RuntimeVersion);
		FfiConverterUint64INSTANCE.Write(writer, value.CircuitCount);
		FfiConverterUint64INSTANCE.Write(writer, value.WitnessCount);
		FfiConverterUint64INSTANCE.Write(writer, value.NativeCount);
		FfiConverterUint64INSTANCE.Write(writer, value.LedgerFieldCount);
		FfiConverterUint64INSTANCE.Write(writer, value.DescriptorCount);
		FfiConverterUint64INSTANCE.Write(writer, value.ExternalContractCount);
		FfiConverterUint64INSTANCE.Write(writer, value.PureCircuitCount);
}

type FfiDestroyerContractMetadata struct {}

func (_ FfiDestroyerContractMetadata) Destroy(value ContractMetadata) {
	value.Destroy()
}

// Named type descriptor (one entry from the IR's `descriptors` map).
type DescriptorEntry struct {
	Name string
	DescriptorJson string
}

func (r *DescriptorEntry) Destroy() {
		FfiDestroyerString{}.Destroy(r.Name);
		FfiDestroyerString{}.Destroy(r.DescriptorJson);
}

type FfiConverterDescriptorEntry struct {}

var FfiConverterDescriptorEntryINSTANCE = FfiConverterDescriptorEntry{}

func (c FfiConverterDescriptorEntry) Lift(rb RustBufferI) DescriptorEntry {
	return LiftFromRustBuffer[DescriptorEntry](c, rb)
}

func (c FfiConverterDescriptorEntry) Read(reader io.Reader) DescriptorEntry {
	return DescriptorEntry {
			FfiConverterStringINSTANCE.Read(reader),
			FfiConverterStringINSTANCE.Read(reader),
	}
}

func (c FfiConverterDescriptorEntry) Lower(value DescriptorEntry) C.RustBuffer {
	return LowerIntoRustBuffer[DescriptorEntry](c, value)
}

func (c FfiConverterDescriptorEntry) LowerExternal(value DescriptorEntry) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[DescriptorEntry](c, value))
}

func (c FfiConverterDescriptorEntry) Write(writer io.Writer, value DescriptorEntry) {
		FfiConverterStringINSTANCE.Write(writer, value.Name);
		FfiConverterStringINSTANCE.Write(writer, value.DescriptorJson);
}

type FfiDestroyerDescriptorEntry struct {}

func (_ FfiDestroyerDescriptorEntry) Destroy(value DescriptorEntry) {
	value.Destroy()
}

type EncPublicKey struct {
	Bytes []byte
}

func (r *EncPublicKey) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.Bytes);
}

type FfiConverterEncPublicKey struct {}

var FfiConverterEncPublicKeyINSTANCE = FfiConverterEncPublicKey{}

func (c FfiConverterEncPublicKey) Lift(rb RustBufferI) EncPublicKey {
	return LiftFromRustBuffer[EncPublicKey](c, rb)
}

func (c FfiConverterEncPublicKey) Read(reader io.Reader) EncPublicKey {
	return EncPublicKey {
			FfiConverterBytesINSTANCE.Read(reader),
	}
}

func (c FfiConverterEncPublicKey) Lower(value EncPublicKey) C.RustBuffer {
	return LowerIntoRustBuffer[EncPublicKey](c, value)
}

func (c FfiConverterEncPublicKey) LowerExternal(value EncPublicKey) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[EncPublicKey](c, value))
}

func (c FfiConverterEncPublicKey) Write(writer io.Writer, value EncPublicKey) {
		FfiConverterBytesINSTANCE.Write(writer, value.Bytes);
}

type FfiDestroyerEncPublicKey struct {}

func (_ FfiDestroyerEncPublicKey) Destroy(value EncPublicKey) {
	value.Destroy()
}

type ExecuteCircuitResultRecord struct {
	NextContractStateBytes []byte
	NextPrivateState RuntimeValue
	Result RuntimeValue
	InputBytes []byte
	OutputBytes []byte
}

func (r *ExecuteCircuitResultRecord) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.NextContractStateBytes);
		FfiDestroyerRuntimeValue{}.Destroy(r.NextPrivateState);
		FfiDestroyerRuntimeValue{}.Destroy(r.Result);
		FfiDestroyerBytes{}.Destroy(r.InputBytes);
		FfiDestroyerBytes{}.Destroy(r.OutputBytes);
}

type FfiConverterExecuteCircuitResultRecord struct {}

var FfiConverterExecuteCircuitResultRecordINSTANCE = FfiConverterExecuteCircuitResultRecord{}

func (c FfiConverterExecuteCircuitResultRecord) Lift(rb RustBufferI) ExecuteCircuitResultRecord {
	return LiftFromRustBuffer[ExecuteCircuitResultRecord](c, rb)
}

func (c FfiConverterExecuteCircuitResultRecord) Read(reader io.Reader) ExecuteCircuitResultRecord {
	return ExecuteCircuitResultRecord {
			FfiConverterBytesINSTANCE.Read(reader),
			FfiConverterRuntimeValueINSTANCE.Read(reader),
			FfiConverterRuntimeValueINSTANCE.Read(reader),
			FfiConverterBytesINSTANCE.Read(reader),
			FfiConverterBytesINSTANCE.Read(reader),
	}
}

func (c FfiConverterExecuteCircuitResultRecord) Lower(value ExecuteCircuitResultRecord) C.RustBuffer {
	return LowerIntoRustBuffer[ExecuteCircuitResultRecord](c, value)
}

func (c FfiConverterExecuteCircuitResultRecord) LowerExternal(value ExecuteCircuitResultRecord) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[ExecuteCircuitResultRecord](c, value))
}

func (c FfiConverterExecuteCircuitResultRecord) Write(writer io.Writer, value ExecuteCircuitResultRecord) {
		FfiConverterBytesINSTANCE.Write(writer, value.NextContractStateBytes);
		FfiConverterRuntimeValueINSTANCE.Write(writer, value.NextPrivateState);
		FfiConverterRuntimeValueINSTANCE.Write(writer, value.Result);
		FfiConverterBytesINSTANCE.Write(writer, value.InputBytes);
		FfiConverterBytesINSTANCE.Write(writer, value.OutputBytes);
}

type FfiDestroyerExecuteCircuitResultRecord struct {}

func (_ FfiDestroyerExecuteCircuitResultRecord) Destroy(value ExecuteCircuitResultRecord) {
	value.Destroy()
}

type HistoricMerkleTreeSnapshot struct {
	Live MerkleTreeSnapshot
	History []MerkleTreeSnapshot
}

func (r *HistoricMerkleTreeSnapshot) Destroy() {
		FfiDestroyerMerkleTreeSnapshot{}.Destroy(r.Live);
		FfiDestroyerSequenceMerkleTreeSnapshot{}.Destroy(r.History);
}

type FfiConverterHistoricMerkleTreeSnapshot struct {}

var FfiConverterHistoricMerkleTreeSnapshotINSTANCE = FfiConverterHistoricMerkleTreeSnapshot{}

func (c FfiConverterHistoricMerkleTreeSnapshot) Lift(rb RustBufferI) HistoricMerkleTreeSnapshot {
	return LiftFromRustBuffer[HistoricMerkleTreeSnapshot](c, rb)
}

func (c FfiConverterHistoricMerkleTreeSnapshot) Read(reader io.Reader) HistoricMerkleTreeSnapshot {
	return HistoricMerkleTreeSnapshot {
			FfiConverterMerkleTreeSnapshotINSTANCE.Read(reader),
			FfiConverterSequenceMerkleTreeSnapshotINSTANCE.Read(reader),
	}
}

func (c FfiConverterHistoricMerkleTreeSnapshot) Lower(value HistoricMerkleTreeSnapshot) C.RustBuffer {
	return LowerIntoRustBuffer[HistoricMerkleTreeSnapshot](c, value)
}

func (c FfiConverterHistoricMerkleTreeSnapshot) LowerExternal(value HistoricMerkleTreeSnapshot) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[HistoricMerkleTreeSnapshot](c, value))
}

func (c FfiConverterHistoricMerkleTreeSnapshot) Write(writer io.Writer, value HistoricMerkleTreeSnapshot) {
		FfiConverterMerkleTreeSnapshotINSTANCE.Write(writer, value.Live);
		FfiConverterSequenceMerkleTreeSnapshotINSTANCE.Write(writer, value.History);
}

type FfiDestroyerHistoricMerkleTreeSnapshot struct {}

func (_ FfiDestroyerHistoricMerkleTreeSnapshot) Destroy(value HistoricMerkleTreeSnapshot) {
	value.Destroy()
}

type InitializeResultRecord struct {
	InitialContractStateBytes []byte
	InitialPrivateState RuntimeValue
}

func (r *InitializeResultRecord) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.InitialContractStateBytes);
		FfiDestroyerRuntimeValue{}.Destroy(r.InitialPrivateState);
}

type FfiConverterInitializeResultRecord struct {}

var FfiConverterInitializeResultRecordINSTANCE = FfiConverterInitializeResultRecord{}

func (c FfiConverterInitializeResultRecord) Lift(rb RustBufferI) InitializeResultRecord {
	return LiftFromRustBuffer[InitializeResultRecord](c, rb)
}

func (c FfiConverterInitializeResultRecord) Read(reader io.Reader) InitializeResultRecord {
	return InitializeResultRecord {
			FfiConverterBytesINSTANCE.Read(reader),
			FfiConverterRuntimeValueINSTANCE.Read(reader),
	}
}

func (c FfiConverterInitializeResultRecord) Lower(value InitializeResultRecord) C.RustBuffer {
	return LowerIntoRustBuffer[InitializeResultRecord](c, value)
}

func (c FfiConverterInitializeResultRecord) LowerExternal(value InitializeResultRecord) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[InitializeResultRecord](c, value))
}

func (c FfiConverterInitializeResultRecord) Write(writer io.Writer, value InitializeResultRecord) {
		FfiConverterBytesINSTANCE.Write(writer, value.InitialContractStateBytes);
		FfiConverterRuntimeValueINSTANCE.Write(writer, value.InitialPrivateState);
}

type FfiDestroyerInitializeResultRecord struct {}

func (_ FfiDestroyerInitializeResultRecord) Destroy(value InitializeResultRecord) {
	value.Destroy()
}

// Point in the embedded elliptic curve. Field elements are little-
// endian 32-byte BLS-scalar repr.
type JubjubPoint struct {
	X []byte
	Y []byte
}

func (r *JubjubPoint) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.X);
		FfiDestroyerBytes{}.Destroy(r.Y);
}

type FfiConverterJubjubPoint struct {}

var FfiConverterJubjubPointINSTANCE = FfiConverterJubjubPoint{}

func (c FfiConverterJubjubPoint) Lift(rb RustBufferI) JubjubPoint {
	return LiftFromRustBuffer[JubjubPoint](c, rb)
}

func (c FfiConverterJubjubPoint) Read(reader io.Reader) JubjubPoint {
	return JubjubPoint {
			FfiConverterBytesINSTANCE.Read(reader),
			FfiConverterBytesINSTANCE.Read(reader),
	}
}

func (c FfiConverterJubjubPoint) Lower(value JubjubPoint) C.RustBuffer {
	return LowerIntoRustBuffer[JubjubPoint](c, value)
}

func (c FfiConverterJubjubPoint) LowerExternal(value JubjubPoint) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[JubjubPoint](c, value))
}

func (c FfiConverterJubjubPoint) Write(writer io.Writer, value JubjubPoint) {
		FfiConverterBytesINSTANCE.Write(writer, value.X);
		FfiConverterBytesINSTANCE.Write(writer, value.Y);
}

type FfiDestroyerJubjubPoint struct {}

func (_ FfiDestroyerJubjubPoint) Destroy(value JubjubPoint) {
	value.Destroy()
}

// One ledger schema entry.
type LedgerFieldInfo struct {
	Name string
	Exported bool
	IndexJson string
	StorageJson string
}

func (r *LedgerFieldInfo) Destroy() {
		FfiDestroyerString{}.Destroy(r.Name);
		FfiDestroyerBool{}.Destroy(r.Exported);
		FfiDestroyerString{}.Destroy(r.IndexJson);
		FfiDestroyerString{}.Destroy(r.StorageJson);
}

type FfiConverterLedgerFieldInfo struct {}

var FfiConverterLedgerFieldInfoINSTANCE = FfiConverterLedgerFieldInfo{}

func (c FfiConverterLedgerFieldInfo) Lift(rb RustBufferI) LedgerFieldInfo {
	return LiftFromRustBuffer[LedgerFieldInfo](c, rb)
}

func (c FfiConverterLedgerFieldInfo) Read(reader io.Reader) LedgerFieldInfo {
	return LedgerFieldInfo {
			FfiConverterStringINSTANCE.Read(reader),
			FfiConverterBoolINSTANCE.Read(reader),
			FfiConverterStringINSTANCE.Read(reader),
			FfiConverterStringINSTANCE.Read(reader),
	}
}

func (c FfiConverterLedgerFieldInfo) Lower(value LedgerFieldInfo) C.RustBuffer {
	return LowerIntoRustBuffer[LedgerFieldInfo](c, value)
}

func (c FfiConverterLedgerFieldInfo) LowerExternal(value LedgerFieldInfo) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[LedgerFieldInfo](c, value))
}

func (c FfiConverterLedgerFieldInfo) Write(writer io.Writer, value LedgerFieldInfo) {
		FfiConverterStringINSTANCE.Write(writer, value.Name);
		FfiConverterBoolINSTANCE.Write(writer, value.Exported);
		FfiConverterStringINSTANCE.Write(writer, value.IndexJson);
		FfiConverterStringINSTANCE.Write(writer, value.StorageJson);
}

type FfiDestroyerLedgerFieldInfo struct {}

func (_ FfiDestroyerLedgerFieldInfo) Destroy(value LedgerFieldInfo) {
	value.Destroy()
}

type MapEntry struct {
	Key RuntimeValue
	Value RuntimeValue
}

func (r *MapEntry) Destroy() {
		FfiDestroyerRuntimeValue{}.Destroy(r.Key);
		FfiDestroyerRuntimeValue{}.Destroy(r.Value);
}

type FfiConverterMapEntry struct {}

var FfiConverterMapEntryINSTANCE = FfiConverterMapEntry{}

func (c FfiConverterMapEntry) Lift(rb RustBufferI) MapEntry {
	return LiftFromRustBuffer[MapEntry](c, rb)
}

func (c FfiConverterMapEntry) Read(reader io.Reader) MapEntry {
	return MapEntry {
			FfiConverterRuntimeValueINSTANCE.Read(reader),
			FfiConverterRuntimeValueINSTANCE.Read(reader),
	}
}

func (c FfiConverterMapEntry) Lower(value MapEntry) C.RustBuffer {
	return LowerIntoRustBuffer[MapEntry](c, value)
}

func (c FfiConverterMapEntry) LowerExternal(value MapEntry) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[MapEntry](c, value))
}

func (c FfiConverterMapEntry) Write(writer io.Writer, value MapEntry) {
		FfiConverterRuntimeValueINSTANCE.Write(writer, value.Key);
		FfiConverterRuntimeValueINSTANCE.Write(writer, value.Value);
}

type FfiDestroyerMapEntry struct {}

func (_ FfiDestroyerMapEntry) Destroy(value MapEntry) {
	value.Destroy()
}

// One key/value pair fed into [`walk_map`] — atoms still raw, so the
// walker can apply the typed descriptors after lookup.
type MapEntryAtoms struct {
	Key AtomBuffer
	Value AtomBuffer
}

func (r *MapEntryAtoms) Destroy() {
		FfiDestroyerAtomBuffer{}.Destroy(r.Key);
		FfiDestroyerAtomBuffer{}.Destroy(r.Value);
}

type FfiConverterMapEntryAtoms struct {}

var FfiConverterMapEntryAtomsINSTANCE = FfiConverterMapEntryAtoms{}

func (c FfiConverterMapEntryAtoms) Lift(rb RustBufferI) MapEntryAtoms {
	return LiftFromRustBuffer[MapEntryAtoms](c, rb)
}

func (c FfiConverterMapEntryAtoms) Read(reader io.Reader) MapEntryAtoms {
	return MapEntryAtoms {
			FfiConverterAtomBufferINSTANCE.Read(reader),
			FfiConverterAtomBufferINSTANCE.Read(reader),
	}
}

func (c FfiConverterMapEntryAtoms) Lower(value MapEntryAtoms) C.RustBuffer {
	return LowerIntoRustBuffer[MapEntryAtoms](c, value)
}

func (c FfiConverterMapEntryAtoms) LowerExternal(value MapEntryAtoms) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[MapEntryAtoms](c, value))
}

func (c FfiConverterMapEntryAtoms) Write(writer io.Writer, value MapEntryAtoms) {
		FfiConverterAtomBufferINSTANCE.Write(writer, value.Key);
		FfiConverterAtomBufferINSTANCE.Write(writer, value.Value);
}

type FfiDestroyerMapEntryAtoms struct {}

func (_ FfiDestroyerMapEntryAtoms) Destroy(value MapEntryAtoms) {
	value.Destroy()
}

// Hash value of a Merkle tree (32-byte digest).
type MerkleTreeDigest struct {
	Field []byte
}

func (r *MerkleTreeDigest) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.Field);
}

type FfiConverterMerkleTreeDigest struct {}

var FfiConverterMerkleTreeDigestINSTANCE = FfiConverterMerkleTreeDigest{}

func (c FfiConverterMerkleTreeDigest) Lift(rb RustBufferI) MerkleTreeDigest {
	return LiftFromRustBuffer[MerkleTreeDigest](c, rb)
}

func (c FfiConverterMerkleTreeDigest) Read(reader io.Reader) MerkleTreeDigest {
	return MerkleTreeDigest {
			FfiConverterBytesINSTANCE.Read(reader),
	}
}

func (c FfiConverterMerkleTreeDigest) Lower(value MerkleTreeDigest) C.RustBuffer {
	return LowerIntoRustBuffer[MerkleTreeDigest](c, value)
}

func (c FfiConverterMerkleTreeDigest) LowerExternal(value MerkleTreeDigest) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[MerkleTreeDigest](c, value))
}

func (c FfiConverterMerkleTreeDigest) Write(writer io.Writer, value MerkleTreeDigest) {
		FfiConverterBytesINSTANCE.Write(writer, value.Field);
}

type FfiDestroyerMerkleTreeDigest struct {}

func (_ FfiDestroyerMerkleTreeDigest) Destroy(value MerkleTreeDigest) {
	value.Destroy()
}

// Path demonstrating inclusion in a Merkle tree. The `leaf` is the
// generic parameter erased through [`RuntimeValue`] so a single
// record type covers every monomorphization.
type MerkleTreePath struct {
	Leaf RuntimeValue
	Path []MerkleTreePathEntry
}

func (r *MerkleTreePath) Destroy() {
		FfiDestroyerRuntimeValue{}.Destroy(r.Leaf);
		FfiDestroyerSequenceMerkleTreePathEntry{}.Destroy(r.Path);
}

type FfiConverterMerkleTreePath struct {}

var FfiConverterMerkleTreePathINSTANCE = FfiConverterMerkleTreePath{}

func (c FfiConverterMerkleTreePath) Lift(rb RustBufferI) MerkleTreePath {
	return LiftFromRustBuffer[MerkleTreePath](c, rb)
}

func (c FfiConverterMerkleTreePath) Read(reader io.Reader) MerkleTreePath {
	return MerkleTreePath {
			FfiConverterRuntimeValueINSTANCE.Read(reader),
			FfiConverterSequenceMerkleTreePathEntryINSTANCE.Read(reader),
	}
}

func (c FfiConverterMerkleTreePath) Lower(value MerkleTreePath) C.RustBuffer {
	return LowerIntoRustBuffer[MerkleTreePath](c, value)
}

func (c FfiConverterMerkleTreePath) LowerExternal(value MerkleTreePath) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[MerkleTreePath](c, value))
}

func (c FfiConverterMerkleTreePath) Write(writer io.Writer, value MerkleTreePath) {
		FfiConverterRuntimeValueINSTANCE.Write(writer, value.Leaf);
		FfiConverterSequenceMerkleTreePathEntryINSTANCE.Write(writer, value.Path);
}

type FfiDestroyerMerkleTreePath struct {}

func (_ FfiDestroyerMerkleTreePath) Destroy(value MerkleTreePath) {
	value.Destroy()
}

// Entry in a Merkle path.
type MerkleTreePathEntry struct {
	Sibling MerkleTreeDigest
	GoesLeft bool
}

func (r *MerkleTreePathEntry) Destroy() {
		FfiDestroyerMerkleTreeDigest{}.Destroy(r.Sibling);
		FfiDestroyerBool{}.Destroy(r.GoesLeft);
}

type FfiConverterMerkleTreePathEntry struct {}

var FfiConverterMerkleTreePathEntryINSTANCE = FfiConverterMerkleTreePathEntry{}

func (c FfiConverterMerkleTreePathEntry) Lift(rb RustBufferI) MerkleTreePathEntry {
	return LiftFromRustBuffer[MerkleTreePathEntry](c, rb)
}

func (c FfiConverterMerkleTreePathEntry) Read(reader io.Reader) MerkleTreePathEntry {
	return MerkleTreePathEntry {
			FfiConverterMerkleTreeDigestINSTANCE.Read(reader),
			FfiConverterBoolINSTANCE.Read(reader),
	}
}

func (c FfiConverterMerkleTreePathEntry) Lower(value MerkleTreePathEntry) C.RustBuffer {
	return LowerIntoRustBuffer[MerkleTreePathEntry](c, value)
}

func (c FfiConverterMerkleTreePathEntry) LowerExternal(value MerkleTreePathEntry) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[MerkleTreePathEntry](c, value))
}

func (c FfiConverterMerkleTreePathEntry) Write(writer io.Writer, value MerkleTreePathEntry) {
		FfiConverterMerkleTreeDigestINSTANCE.Write(writer, value.Sibling);
		FfiConverterBoolINSTANCE.Write(writer, value.GoesLeft);
}

type FfiDestroyerMerkleTreePathEntry struct {}

func (_ FfiDestroyerMerkleTreePathEntry) Destroy(value MerkleTreePathEntry) {
	value.Destroy()
}

type MerkleTreeSnapshot struct {
	Root []byte
	Height uint32
}

func (r *MerkleTreeSnapshot) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.Root);
		FfiDestroyerUint32{}.Destroy(r.Height);
}

type FfiConverterMerkleTreeSnapshot struct {}

var FfiConverterMerkleTreeSnapshotINSTANCE = FfiConverterMerkleTreeSnapshot{}

func (c FfiConverterMerkleTreeSnapshot) Lift(rb RustBufferI) MerkleTreeSnapshot {
	return LiftFromRustBuffer[MerkleTreeSnapshot](c, rb)
}

func (c FfiConverterMerkleTreeSnapshot) Read(reader io.Reader) MerkleTreeSnapshot {
	return MerkleTreeSnapshot {
			FfiConverterBytesINSTANCE.Read(reader),
			FfiConverterUint32INSTANCE.Read(reader),
	}
}

func (c FfiConverterMerkleTreeSnapshot) Lower(value MerkleTreeSnapshot) C.RustBuffer {
	return LowerIntoRustBuffer[MerkleTreeSnapshot](c, value)
}

func (c FfiConverterMerkleTreeSnapshot) LowerExternal(value MerkleTreeSnapshot) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[MerkleTreeSnapshot](c, value))
}

func (c FfiConverterMerkleTreeSnapshot) Write(writer io.Writer, value MerkleTreeSnapshot) {
		FfiConverterBytesINSTANCE.Write(writer, value.Root);
		FfiConverterUint32INSTANCE.Write(writer, value.Height);
}

type FfiDestroyerMerkleTreeSnapshot struct {}

func (_ FfiDestroyerMerkleTreeSnapshot) Destroy(value MerkleTreeSnapshot) {
	value.Destroy()
}

// Signature for one native — a host-symbol-bound function imported
// from the Compact runtime (e.g. arithmetic primitives).
type NativeSignature struct {
	Name string
	HostSymbol string
	Class string
	Arguments []ArgumentSignature
	ResultTypeJson string
}

func (r *NativeSignature) Destroy() {
		FfiDestroyerString{}.Destroy(r.Name);
		FfiDestroyerString{}.Destroy(r.HostSymbol);
		FfiDestroyerString{}.Destroy(r.Class);
		FfiDestroyerSequenceArgumentSignature{}.Destroy(r.Arguments);
		FfiDestroyerString{}.Destroy(r.ResultTypeJson);
}

type FfiConverterNativeSignature struct {}

var FfiConverterNativeSignatureINSTANCE = FfiConverterNativeSignature{}

func (c FfiConverterNativeSignature) Lift(rb RustBufferI) NativeSignature {
	return LiftFromRustBuffer[NativeSignature](c, rb)
}

func (c FfiConverterNativeSignature) Read(reader io.Reader) NativeSignature {
	return NativeSignature {
			FfiConverterStringINSTANCE.Read(reader),
			FfiConverterStringINSTANCE.Read(reader),
			FfiConverterStringINSTANCE.Read(reader),
			FfiConverterSequenceArgumentSignatureINSTANCE.Read(reader),
			FfiConverterStringINSTANCE.Read(reader),
	}
}

func (c FfiConverterNativeSignature) Lower(value NativeSignature) C.RustBuffer {
	return LowerIntoRustBuffer[NativeSignature](c, value)
}

func (c FfiConverterNativeSignature) LowerExternal(value NativeSignature) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[NativeSignature](c, value))
}

func (c FfiConverterNativeSignature) Write(writer io.Writer, value NativeSignature) {
		FfiConverterStringINSTANCE.Write(writer, value.Name);
		FfiConverterStringINSTANCE.Write(writer, value.HostSymbol);
		FfiConverterStringINSTANCE.Write(writer, value.Class);
		FfiConverterSequenceArgumentSignatureINSTANCE.Write(writer, value.Arguments);
		FfiConverterStringINSTANCE.Write(writer, value.ResultTypeJson);
}

type FfiDestroyerNativeSignature struct {}

func (_ FfiDestroyerNativeSignature) Destroy(value NativeSignature) {
	value.Destroy()
}

type PrivateStateId struct {
	Value string
}

func (r *PrivateStateId) Destroy() {
		FfiDestroyerString{}.Destroy(r.Value);
}

type FfiConverterPrivateStateId struct {}

var FfiConverterPrivateStateIdINSTANCE = FfiConverterPrivateStateId{}

func (c FfiConverterPrivateStateId) Lift(rb RustBufferI) PrivateStateId {
	return LiftFromRustBuffer[PrivateStateId](c, rb)
}

func (c FfiConverterPrivateStateId) Read(reader io.Reader) PrivateStateId {
	return PrivateStateId {
			FfiConverterStringINSTANCE.Read(reader),
	}
}

func (c FfiConverterPrivateStateId) Lower(value PrivateStateId) C.RustBuffer {
	return LowerIntoRustBuffer[PrivateStateId](c, value)
}

func (c FfiConverterPrivateStateId) LowerExternal(value PrivateStateId) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[PrivateStateId](c, value))
}

func (c FfiConverterPrivateStateId) Write(writer io.Writer, value PrivateStateId) {
		FfiConverterStringINSTANCE.Write(writer, value.Value);
}

type FfiDestroyerPrivateStateId struct {}

func (_ FfiDestroyerPrivateStateId) Destroy(value PrivateStateId) {
	value.Destroy()
}

type ProverKey struct {
	Bytes []byte
}

func (r *ProverKey) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.Bytes);
}

type FfiConverterProverKey struct {}

var FfiConverterProverKeyINSTANCE = FfiConverterProverKey{}

func (c FfiConverterProverKey) Lift(rb RustBufferI) ProverKey {
	return LiftFromRustBuffer[ProverKey](c, rb)
}

func (c FfiConverterProverKey) Read(reader io.Reader) ProverKey {
	return ProverKey {
			FfiConverterBytesINSTANCE.Read(reader),
	}
}

func (c FfiConverterProverKey) Lower(value ProverKey) C.RustBuffer {
	return LowerIntoRustBuffer[ProverKey](c, value)
}

func (c FfiConverterProverKey) LowerExternal(value ProverKey) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[ProverKey](c, value))
}

func (c FfiConverterProverKey) Write(writer io.Writer, value ProverKey) {
		FfiConverterBytesINSTANCE.Write(writer, value.Bytes);
}

type FfiDestroyerProverKey struct {}

func (_ FfiDestroyerProverKey) Destroy(value ProverKey) {
	value.Destroy()
}

type RuntimeValueEntry struct {
	Key string
	Value RuntimeValue
}

func (r *RuntimeValueEntry) Destroy() {
		FfiDestroyerString{}.Destroy(r.Key);
		FfiDestroyerRuntimeValue{}.Destroy(r.Value);
}

type FfiConverterRuntimeValueEntry struct {}

var FfiConverterRuntimeValueEntryINSTANCE = FfiConverterRuntimeValueEntry{}

func (c FfiConverterRuntimeValueEntry) Lift(rb RustBufferI) RuntimeValueEntry {
	return LiftFromRustBuffer[RuntimeValueEntry](c, rb)
}

func (c FfiConverterRuntimeValueEntry) Read(reader io.Reader) RuntimeValueEntry {
	return RuntimeValueEntry {
			FfiConverterStringINSTANCE.Read(reader),
			FfiConverterRuntimeValueINSTANCE.Read(reader),
	}
}

func (c FfiConverterRuntimeValueEntry) Lower(value RuntimeValueEntry) C.RustBuffer {
	return LowerIntoRustBuffer[RuntimeValueEntry](c, value)
}

func (c FfiConverterRuntimeValueEntry) LowerExternal(value RuntimeValueEntry) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[RuntimeValueEntry](c, value))
}

func (c FfiConverterRuntimeValueEntry) Write(writer io.Writer, value RuntimeValueEntry) {
		FfiConverterStringINSTANCE.Write(writer, value.Key);
		FfiConverterRuntimeValueINSTANCE.Write(writer, value.Value);
}

type FfiDestroyerRuntimeValueEntry struct {}

func (_ FfiDestroyerRuntimeValueEntry) Destroy(value RuntimeValueEntry) {
	value.Destroy()
}

type TransactionHash struct {
	Value string
}

func (r *TransactionHash) Destroy() {
		FfiDestroyerString{}.Destroy(r.Value);
}

type FfiConverterTransactionHash struct {}

var FfiConverterTransactionHashINSTANCE = FfiConverterTransactionHash{}

func (c FfiConverterTransactionHash) Lift(rb RustBufferI) TransactionHash {
	return LiftFromRustBuffer[TransactionHash](c, rb)
}

func (c FfiConverterTransactionHash) Read(reader io.Reader) TransactionHash {
	return TransactionHash {
			FfiConverterStringINSTANCE.Read(reader),
	}
}

func (c FfiConverterTransactionHash) Lower(value TransactionHash) C.RustBuffer {
	return LowerIntoRustBuffer[TransactionHash](c, value)
}

func (c FfiConverterTransactionHash) LowerExternal(value TransactionHash) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[TransactionHash](c, value))
}

func (c FfiConverterTransactionHash) Write(writer io.Writer, value TransactionHash) {
		FfiConverterStringINSTANCE.Write(writer, value.Value);
}

type FfiDestroyerTransactionHash struct {}

func (_ FfiDestroyerTransactionHash) Destroy(value TransactionHash) {
	value.Destroy()
}

type TransactionId struct {
	Value string
}

func (r *TransactionId) Destroy() {
		FfiDestroyerString{}.Destroy(r.Value);
}

type FfiConverterTransactionId struct {}

var FfiConverterTransactionIdINSTANCE = FfiConverterTransactionId{}

func (c FfiConverterTransactionId) Lift(rb RustBufferI) TransactionId {
	return LiftFromRustBuffer[TransactionId](c, rb)
}

func (c FfiConverterTransactionId) Read(reader io.Reader) TransactionId {
	return TransactionId {
			FfiConverterStringINSTANCE.Read(reader),
	}
}

func (c FfiConverterTransactionId) Lower(value TransactionId) C.RustBuffer {
	return LowerIntoRustBuffer[TransactionId](c, value)
}

func (c FfiConverterTransactionId) LowerExternal(value TransactionId) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[TransactionId](c, value))
}

func (c FfiConverterTransactionId) Write(writer io.Writer, value TransactionId) {
		FfiConverterStringINSTANCE.Write(writer, value.Value);
}

type FfiDestroyerTransactionId struct {}

func (_ FfiDestroyerTransactionId) Destroy(value TransactionId) {
	value.Destroy()
}

type VerifierKey struct {
	Bytes []byte
}

func (r *VerifierKey) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.Bytes);
}

type FfiConverterVerifierKey struct {}

var FfiConverterVerifierKeyINSTANCE = FfiConverterVerifierKey{}

func (c FfiConverterVerifierKey) Lift(rb RustBufferI) VerifierKey {
	return LiftFromRustBuffer[VerifierKey](c, rb)
}

func (c FfiConverterVerifierKey) Read(reader io.Reader) VerifierKey {
	return VerifierKey {
			FfiConverterBytesINSTANCE.Read(reader),
	}
}

func (c FfiConverterVerifierKey) Lower(value VerifierKey) C.RustBuffer {
	return LowerIntoRustBuffer[VerifierKey](c, value)
}

func (c FfiConverterVerifierKey) LowerExternal(value VerifierKey) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[VerifierKey](c, value))
}

func (c FfiConverterVerifierKey) Write(writer io.Writer, value VerifierKey) {
		FfiConverterBytesINSTANCE.Write(writer, value.Bytes);
}

type FfiDestroyerVerifierKey struct {}

func (_ FfiDestroyerVerifierKey) Destroy(value VerifierKey) {
	value.Destroy()
}

// Result of one witness invocation. The `observed` value is what the
// circuit reads; `next_private_state` is the rotated private state
// the host wants persisted for follow-up calls.
type WitnessInvocation struct {
	Observed RuntimeValue
	NextPrivateState RuntimeValue
}

func (r *WitnessInvocation) Destroy() {
		FfiDestroyerRuntimeValue{}.Destroy(r.Observed);
		FfiDestroyerRuntimeValue{}.Destroy(r.NextPrivateState);
}

type FfiConverterWitnessInvocation struct {}

var FfiConverterWitnessInvocationINSTANCE = FfiConverterWitnessInvocation{}

func (c FfiConverterWitnessInvocation) Lift(rb RustBufferI) WitnessInvocation {
	return LiftFromRustBuffer[WitnessInvocation](c, rb)
}

func (c FfiConverterWitnessInvocation) Read(reader io.Reader) WitnessInvocation {
	return WitnessInvocation {
			FfiConverterRuntimeValueINSTANCE.Read(reader),
			FfiConverterRuntimeValueINSTANCE.Read(reader),
	}
}

func (c FfiConverterWitnessInvocation) Lower(value WitnessInvocation) C.RustBuffer {
	return LowerIntoRustBuffer[WitnessInvocation](c, value)
}

func (c FfiConverterWitnessInvocation) LowerExternal(value WitnessInvocation) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[WitnessInvocation](c, value))
}

func (c FfiConverterWitnessInvocation) Write(writer io.Writer, value WitnessInvocation) {
		FfiConverterRuntimeValueINSTANCE.Write(writer, value.Observed);
		FfiConverterRuntimeValueINSTANCE.Write(writer, value.NextPrivateState);
}

type FfiDestroyerWitnessInvocation struct {}

func (_ FfiDestroyerWitnessInvocation) Destroy(value WitnessInvocation) {
	value.Destroy()
}

// Signature for one witness. Witnesses are host-implemented — hosts
// use this list to plan their [`crate::witnesses::Witnesses`]
// callback's dispatch table.
type WitnessSignature struct {
	Name string
	Arguments []ArgumentSignature
	ResultTypeJson string
}

func (r *WitnessSignature) Destroy() {
		FfiDestroyerString{}.Destroy(r.Name);
		FfiDestroyerSequenceArgumentSignature{}.Destroy(r.Arguments);
		FfiDestroyerString{}.Destroy(r.ResultTypeJson);
}

type FfiConverterWitnessSignature struct {}

var FfiConverterWitnessSignatureINSTANCE = FfiConverterWitnessSignature{}

func (c FfiConverterWitnessSignature) Lift(rb RustBufferI) WitnessSignature {
	return LiftFromRustBuffer[WitnessSignature](c, rb)
}

func (c FfiConverterWitnessSignature) Read(reader io.Reader) WitnessSignature {
	return WitnessSignature {
			FfiConverterStringINSTANCE.Read(reader),
			FfiConverterSequenceArgumentSignatureINSTANCE.Read(reader),
			FfiConverterStringINSTANCE.Read(reader),
	}
}

func (c FfiConverterWitnessSignature) Lower(value WitnessSignature) C.RustBuffer {
	return LowerIntoRustBuffer[WitnessSignature](c, value)
}

func (c FfiConverterWitnessSignature) LowerExternal(value WitnessSignature) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[WitnessSignature](c, value))
}

func (c FfiConverterWitnessSignature) Write(writer io.Writer, value WitnessSignature) {
		FfiConverterStringINSTANCE.Write(writer, value.Name);
		FfiConverterSequenceArgumentSignatureINSTANCE.Write(writer, value.Arguments);
		FfiConverterStringINSTANCE.Write(writer, value.ResultTypeJson);
}

type FfiDestroyerWitnessSignature struct {}

func (_ FfiDestroyerWitnessSignature) Destroy(value WitnessSignature) {
	value.Destroy()
}

type ZkConfig struct {
	CircuitId CircuitId
	ProverKey ProverKey
	VerifierKey VerifierKey
	Zkir Zkir
}

func (r *ZkConfig) Destroy() {
		FfiDestroyerCircuitId{}.Destroy(r.CircuitId);
		FfiDestroyerProverKey{}.Destroy(r.ProverKey);
		FfiDestroyerVerifierKey{}.Destroy(r.VerifierKey);
		FfiDestroyerZkir{}.Destroy(r.Zkir);
}

type FfiConverterZkConfig struct {}

var FfiConverterZkConfigINSTANCE = FfiConverterZkConfig{}

func (c FfiConverterZkConfig) Lift(rb RustBufferI) ZkConfig {
	return LiftFromRustBuffer[ZkConfig](c, rb)
}

func (c FfiConverterZkConfig) Read(reader io.Reader) ZkConfig {
	return ZkConfig {
			FfiConverterCircuitIdINSTANCE.Read(reader),
			FfiConverterProverKeyINSTANCE.Read(reader),
			FfiConverterVerifierKeyINSTANCE.Read(reader),
			FfiConverterZkirINSTANCE.Read(reader),
	}
}

func (c FfiConverterZkConfig) Lower(value ZkConfig) C.RustBuffer {
	return LowerIntoRustBuffer[ZkConfig](c, value)
}

func (c FfiConverterZkConfig) LowerExternal(value ZkConfig) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[ZkConfig](c, value))
}

func (c FfiConverterZkConfig) Write(writer io.Writer, value ZkConfig) {
		FfiConverterCircuitIdINSTANCE.Write(writer, value.CircuitId);
		FfiConverterProverKeyINSTANCE.Write(writer, value.ProverKey);
		FfiConverterVerifierKeyINSTANCE.Write(writer, value.VerifierKey);
		FfiConverterZkirINSTANCE.Write(writer, value.Zkir);
}

type FfiDestroyerZkConfig struct {}

func (_ FfiDestroyerZkConfig) Destroy(value ZkConfig) {
	value.Destroy()
}

type Zkir struct {
	Bytes []byte
}

func (r *Zkir) Destroy() {
		FfiDestroyerBytes{}.Destroy(r.Bytes);
}

type FfiConverterZkir struct {}

var FfiConverterZkirINSTANCE = FfiConverterZkir{}

func (c FfiConverterZkir) Lift(rb RustBufferI) Zkir {
	return LiftFromRustBuffer[Zkir](c, rb)
}

func (c FfiConverterZkir) Read(reader io.Reader) Zkir {
	return Zkir {
			FfiConverterBytesINSTANCE.Read(reader),
	}
}

func (c FfiConverterZkir) Lower(value Zkir) C.RustBuffer {
	return LowerIntoRustBuffer[Zkir](c, value)
}

func (c FfiConverterZkir) LowerExternal(value Zkir) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[Zkir](c, value))
}

func (c FfiConverterZkir) Write(writer io.Writer, value Zkir) {
		FfiConverterBytesINSTANCE.Write(writer, value.Bytes);
}

type FfiDestroyerZkir struct {}

func (_ FfiDestroyerZkir) Destroy(value Zkir) {
	value.Destroy()
}
// Errors raised by `moonproof-runtime-ffi` callbacks. Every variant
// flattens to `{ details: String }` for cross-binding portability.
type RuntimeError struct {
	err error
}

// Convenience method to turn *RuntimeError into error
// Avoiding treating nil pointer as non nil error interface
func (err *RuntimeError) AsError() error {
	if err == nil {
		return nil
	} else {
		return err
	}
}

func (err RuntimeError) Error() string {
	return fmt.Sprintf("RuntimeError: %s", err.err.Error())
}

func (err RuntimeError) Unwrap() error {
	return err.err
}

// Err* are used for checking error type with `errors.Is`
var ErrRuntimeErrorRuntime = fmt.Errorf("RuntimeErrorRuntime")

// Variant structs
// Free-form runtime-side error.
type RuntimeErrorRuntime struct {
	Details string
}
// Free-form runtime-side error.
func NewRuntimeErrorRuntime(
	details string,
) *RuntimeError {
	return &RuntimeError { err: &RuntimeErrorRuntime {
			Details: details,} }
}

func (e RuntimeErrorRuntime) destroy() {
		FfiDestroyerString{}.Destroy(e.Details)
}


func (err RuntimeErrorRuntime) Error() string {
	return fmt.Sprint("Runtime",
		": ",
		
		"Details=",
		err.Details,
	)
}

func (self RuntimeErrorRuntime) Is(target error) bool {
	return target == ErrRuntimeErrorRuntime
}

type FfiConverterRuntimeError struct{}

var FfiConverterRuntimeErrorINSTANCE = FfiConverterRuntimeError{}

func (c FfiConverterRuntimeError) Lift(eb RustBufferI) *RuntimeError {
	return LiftFromRustBuffer[*RuntimeError](c, eb)
}

func (c FfiConverterRuntimeError) Lower(value *RuntimeError) C.RustBuffer {
	return LowerIntoRustBuffer[*RuntimeError](c, value)
}

func (c FfiConverterRuntimeError) LowerExternal(value *RuntimeError) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[*RuntimeError](c, value))
}

func (c FfiConverterRuntimeError) Read(reader io.Reader) *RuntimeError {
	errorID := readUint32(reader)

	switch errorID {
	case 1:
		return &RuntimeError{ &RuntimeErrorRuntime{
			Details: FfiConverterStringINSTANCE.Read(reader),
		}}
	default:
		panic(fmt.Sprintf("Unknown error code %d in FfiConverterRuntimeError.Read()", errorID))
	}
}

func (c FfiConverterRuntimeError) Write(writer io.Writer, value *RuntimeError) {
	switch variantValue := value.err.(type) {
		case *RuntimeErrorRuntime:
			writeInt32(writer, 1)
			FfiConverterStringINSTANCE.Write(writer, variantValue.Details)
		default:
			_ = variantValue
			panic(fmt.Sprintf("invalid error value `%v` in FfiConverterRuntimeError.Write", value))
	}
}

type FfiDestroyerRuntimeError struct {}

func (_ FfiDestroyerRuntimeError) Destroy(value *RuntimeError) {
	switch variantValue := value.err.(type) {
		case RuntimeErrorRuntime:
			variantValue.destroy()
		default:
			_ = variantValue
			panic(fmt.Sprintf("invalid error value `%v` in FfiDestroyerRuntimeError.Destroy", value))
	}
}



type RuntimeValue interface {
	Destroy()
}
type RuntimeValueNull struct {
}

func (e RuntimeValueNull) Destroy() {
}
type RuntimeValueBool struct {
	Value bool
}

func (e RuntimeValueBool) Destroy() {
		FfiDestroyerBool{}.Destroy(e.Value);
}
// `i128` carried as decimal string — no native 128-bit type
// across UniFFI bindings.
type RuntimeValueInt struct {
	Value string
}

func (e RuntimeValueInt) Destroy() {
		FfiDestroyerString{}.Destroy(e.Value);
}
type RuntimeValueBytes struct {
	Value []byte
}

func (e RuntimeValueBytes) Destroy() {
		FfiDestroyerBytes{}.Destroy(e.Value);
}
type RuntimeValueStr struct {
	Value string
}

func (e RuntimeValueStr) Destroy() {
		FfiDestroyerString{}.Destroy(e.Value);
}
type RuntimeValueArray struct {
	Items []RuntimeValue
}

func (e RuntimeValueArray) Destroy() {
		FfiDestroyerSequenceRuntimeValue{}.Destroy(e.Items);
}
type RuntimeValueObject struct {
	Entries []RuntimeValueEntry
}

func (e RuntimeValueObject) Destroy() {
		FfiDestroyerSequenceRuntimeValueEntry{}.Destroy(e.Entries);
}

type FfiConverterRuntimeValue struct {}

var FfiConverterRuntimeValueINSTANCE = FfiConverterRuntimeValue{}

func (c FfiConverterRuntimeValue) Lift(rb RustBufferI) RuntimeValue {
	return LiftFromRustBuffer[RuntimeValue](c, rb)
}

func (c FfiConverterRuntimeValue) Lower(value RuntimeValue) C.RustBuffer {
	return LowerIntoRustBuffer[RuntimeValue](c, value)
}

func (c FfiConverterRuntimeValue) LowerExternal(value RuntimeValue) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[RuntimeValue](c, value))
}
func (FfiConverterRuntimeValue) Read(reader io.Reader) RuntimeValue {
	id := readInt32(reader)
	switch (id) {
		case 1:
			return RuntimeValueNull{
			};
		case 2:
			return RuntimeValueBool{
				FfiConverterBoolINSTANCE.Read(reader),
			};
		case 3:
			return RuntimeValueInt{
				FfiConverterStringINSTANCE.Read(reader),
			};
		case 4:
			return RuntimeValueBytes{
				FfiConverterBytesINSTANCE.Read(reader),
			};
		case 5:
			return RuntimeValueStr{
				FfiConverterStringINSTANCE.Read(reader),
			};
		case 6:
			return RuntimeValueArray{
				FfiConverterSequenceRuntimeValueINSTANCE.Read(reader),
			};
		case 7:
			return RuntimeValueObject{
				FfiConverterSequenceRuntimeValueEntryINSTANCE.Read(reader),
			};
		default:
			panic(fmt.Sprintf("invalid enum value %v in FfiConverterRuntimeValue.Read()", id));
	}
}

func (FfiConverterRuntimeValue) Write(writer io.Writer, value RuntimeValue) {
	switch variant_value := value.(type) {
		case RuntimeValueNull:
			writeInt32(writer, 1)
		case RuntimeValueBool:
			writeInt32(writer, 2)
			FfiConverterBoolINSTANCE.Write(writer, variant_value.Value)
		case RuntimeValueInt:
			writeInt32(writer, 3)
			FfiConverterStringINSTANCE.Write(writer, variant_value.Value)
		case RuntimeValueBytes:
			writeInt32(writer, 4)
			FfiConverterBytesINSTANCE.Write(writer, variant_value.Value)
		case RuntimeValueStr:
			writeInt32(writer, 5)
			FfiConverterStringINSTANCE.Write(writer, variant_value.Value)
		case RuntimeValueArray:
			writeInt32(writer, 6)
			FfiConverterSequenceRuntimeValueINSTANCE.Write(writer, variant_value.Items)
		case RuntimeValueObject:
			writeInt32(writer, 7)
			FfiConverterSequenceRuntimeValueEntryINSTANCE.Write(writer, variant_value.Entries)
		default:
			_ = variant_value
			panic(fmt.Sprintf("invalid enum value `%v` in FfiConverterRuntimeValue.Write", value))
	}
}

type FfiDestroyerRuntimeValue struct {}

func (_ FfiDestroyerRuntimeValue) Destroy(value RuntimeValue) {
	value.Destroy()
}



type FfiConverterOptionalInt64 struct{}

var FfiConverterOptionalInt64INSTANCE = FfiConverterOptionalInt64{}

func (c FfiConverterOptionalInt64) Lift(rb RustBufferI) *int64 {
	return LiftFromRustBuffer[*int64](c, rb)
}

func (_ FfiConverterOptionalInt64) Read(reader io.Reader) *int64 {
	if readInt8(reader) == 0 {
		return nil
	}
	temp := FfiConverterInt64INSTANCE.Read(reader)
	return &temp
}

func (c FfiConverterOptionalInt64) Lower(value *int64) C.RustBuffer {
	return LowerIntoRustBuffer[*int64](c, value)
}

func (c FfiConverterOptionalInt64) LowerExternal(value *int64) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[*int64](c, value))
}

func (_ FfiConverterOptionalInt64) Write(writer io.Writer, value *int64) {
	if value == nil {
		writeInt8(writer, 0)
	} else {
		writeInt8(writer, 1)
		FfiConverterInt64INSTANCE.Write(writer, *value)
	}
}

type FfiDestroyerOptionalInt64 struct {}

func (_ FfiDestroyerOptionalInt64) Destroy(value *int64) {
	if value != nil {
		FfiDestroyerInt64{}.Destroy(*value)
	}
}


type FfiConverterOptionalString struct{}

var FfiConverterOptionalStringINSTANCE = FfiConverterOptionalString{}

func (c FfiConverterOptionalString) Lift(rb RustBufferI) *string {
	return LiftFromRustBuffer[*string](c, rb)
}

func (_ FfiConverterOptionalString) Read(reader io.Reader) *string {
	if readInt8(reader) == 0 {
		return nil
	}
	temp := FfiConverterStringINSTANCE.Read(reader)
	return &temp
}

func (c FfiConverterOptionalString) Lower(value *string) C.RustBuffer {
	return LowerIntoRustBuffer[*string](c, value)
}

func (c FfiConverterOptionalString) LowerExternal(value *string) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[*string](c, value))
}

func (_ FfiConverterOptionalString) Write(writer io.Writer, value *string) {
	if value == nil {
		writeInt8(writer, 0)
	} else {
		writeInt8(writer, 1)
		FfiConverterStringINSTANCE.Write(writer, *value)
	}
}

type FfiDestroyerOptionalString struct {}

func (_ FfiDestroyerOptionalString) Destroy(value *string) {
	if value != nil {
		FfiDestroyerString{}.Destroy(*value)
	}
}


type FfiConverterOptionalBytes struct{}

var FfiConverterOptionalBytesINSTANCE = FfiConverterOptionalBytes{}

func (c FfiConverterOptionalBytes) Lift(rb RustBufferI) *[]byte {
	return LiftFromRustBuffer[*[]byte](c, rb)
}

func (_ FfiConverterOptionalBytes) Read(reader io.Reader) *[]byte {
	if readInt8(reader) == 0 {
		return nil
	}
	temp := FfiConverterBytesINSTANCE.Read(reader)
	return &temp
}

func (c FfiConverterOptionalBytes) Lower(value *[]byte) C.RustBuffer {
	return LowerIntoRustBuffer[*[]byte](c, value)
}

func (c FfiConverterOptionalBytes) LowerExternal(value *[]byte) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[*[]byte](c, value))
}

func (_ FfiConverterOptionalBytes) Write(writer io.Writer, value *[]byte) {
	if value == nil {
		writeInt8(writer, 0)
	} else {
		writeInt8(writer, 1)
		FfiConverterBytesINSTANCE.Write(writer, *value)
	}
}

type FfiDestroyerOptionalBytes struct {}

func (_ FfiDestroyerOptionalBytes) Destroy(value *[]byte) {
	if value != nil {
		FfiDestroyerBytes{}.Destroy(*value)
	}
}


type FfiConverterSequenceString struct{}

var FfiConverterSequenceStringINSTANCE = FfiConverterSequenceString{}

func (c FfiConverterSequenceString) Lift(rb RustBufferI) []string {
	return LiftFromRustBuffer[[]string](c, rb)
}

func (c FfiConverterSequenceString) Read(reader io.Reader) []string {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]string, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterStringINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceString) Lower(value []string) C.RustBuffer {
	return LowerIntoRustBuffer[[]string](c, value)
}

func (c FfiConverterSequenceString) LowerExternal(value []string) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]string](c, value))
}

func (c FfiConverterSequenceString) Write(writer io.Writer, value []string) {
	if len(value) > math.MaxInt32 {
		panic("[]string is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterStringINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceString struct {}

func (FfiDestroyerSequenceString) Destroy(sequence []string) {
	for _, value := range sequence {
		FfiDestroyerString{}.Destroy(value)	
	}
}


type FfiConverterSequenceBytes struct{}

var FfiConverterSequenceBytesINSTANCE = FfiConverterSequenceBytes{}

func (c FfiConverterSequenceBytes) Lift(rb RustBufferI) [][]byte {
	return LiftFromRustBuffer[[][]byte](c, rb)
}

func (c FfiConverterSequenceBytes) Read(reader io.Reader) [][]byte {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([][]byte, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterBytesINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceBytes) Lower(value [][]byte) C.RustBuffer {
	return LowerIntoRustBuffer[[][]byte](c, value)
}

func (c FfiConverterSequenceBytes) LowerExternal(value [][]byte) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[][]byte](c, value))
}

func (c FfiConverterSequenceBytes) Write(writer io.Writer, value [][]byte) {
	if len(value) > math.MaxInt32 {
		panic("[][]byte is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterBytesINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceBytes struct {}

func (FfiDestroyerSequenceBytes) Destroy(sequence [][]byte) {
	for _, value := range sequence {
		FfiDestroyerBytes{}.Destroy(value)	
	}
}


type FfiConverterSequenceArgumentSignature struct{}

var FfiConverterSequenceArgumentSignatureINSTANCE = FfiConverterSequenceArgumentSignature{}

func (c FfiConverterSequenceArgumentSignature) Lift(rb RustBufferI) []ArgumentSignature {
	return LiftFromRustBuffer[[]ArgumentSignature](c, rb)
}

func (c FfiConverterSequenceArgumentSignature) Read(reader io.Reader) []ArgumentSignature {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]ArgumentSignature, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterArgumentSignatureINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceArgumentSignature) Lower(value []ArgumentSignature) C.RustBuffer {
	return LowerIntoRustBuffer[[]ArgumentSignature](c, value)
}

func (c FfiConverterSequenceArgumentSignature) LowerExternal(value []ArgumentSignature) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]ArgumentSignature](c, value))
}

func (c FfiConverterSequenceArgumentSignature) Write(writer io.Writer, value []ArgumentSignature) {
	if len(value) > math.MaxInt32 {
		panic("[]ArgumentSignature is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterArgumentSignatureINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceArgumentSignature struct {}

func (FfiDestroyerSequenceArgumentSignature) Destroy(sequence []ArgumentSignature) {
	for _, value := range sequence {
		FfiDestroyerArgumentSignature{}.Destroy(value)	
	}
}


type FfiConverterSequenceAtomBuffer struct{}

var FfiConverterSequenceAtomBufferINSTANCE = FfiConverterSequenceAtomBuffer{}

func (c FfiConverterSequenceAtomBuffer) Lift(rb RustBufferI) []AtomBuffer {
	return LiftFromRustBuffer[[]AtomBuffer](c, rb)
}

func (c FfiConverterSequenceAtomBuffer) Read(reader io.Reader) []AtomBuffer {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]AtomBuffer, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterAtomBufferINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceAtomBuffer) Lower(value []AtomBuffer) C.RustBuffer {
	return LowerIntoRustBuffer[[]AtomBuffer](c, value)
}

func (c FfiConverterSequenceAtomBuffer) LowerExternal(value []AtomBuffer) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]AtomBuffer](c, value))
}

func (c FfiConverterSequenceAtomBuffer) Write(writer io.Writer, value []AtomBuffer) {
	if len(value) > math.MaxInt32 {
		panic("[]AtomBuffer is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterAtomBufferINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceAtomBuffer struct {}

func (FfiDestroyerSequenceAtomBuffer) Destroy(sequence []AtomBuffer) {
	for _, value := range sequence {
		FfiDestroyerAtomBuffer{}.Destroy(value)	
	}
}


type FfiConverterSequenceCircuitId struct{}

var FfiConverterSequenceCircuitIdINSTANCE = FfiConverterSequenceCircuitId{}

func (c FfiConverterSequenceCircuitId) Lift(rb RustBufferI) []CircuitId {
	return LiftFromRustBuffer[[]CircuitId](c, rb)
}

func (c FfiConverterSequenceCircuitId) Read(reader io.Reader) []CircuitId {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]CircuitId, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterCircuitIdINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceCircuitId) Lower(value []CircuitId) C.RustBuffer {
	return LowerIntoRustBuffer[[]CircuitId](c, value)
}

func (c FfiConverterSequenceCircuitId) LowerExternal(value []CircuitId) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]CircuitId](c, value))
}

func (c FfiConverterSequenceCircuitId) Write(writer io.Writer, value []CircuitId) {
	if len(value) > math.MaxInt32 {
		panic("[]CircuitId is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterCircuitIdINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceCircuitId struct {}

func (FfiDestroyerSequenceCircuitId) Destroy(sequence []CircuitId) {
	for _, value := range sequence {
		FfiDestroyerCircuitId{}.Destroy(value)	
	}
}


type FfiConverterSequenceCircuitSignature struct{}

var FfiConverterSequenceCircuitSignatureINSTANCE = FfiConverterSequenceCircuitSignature{}

func (c FfiConverterSequenceCircuitSignature) Lift(rb RustBufferI) []CircuitSignature {
	return LiftFromRustBuffer[[]CircuitSignature](c, rb)
}

func (c FfiConverterSequenceCircuitSignature) Read(reader io.Reader) []CircuitSignature {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]CircuitSignature, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterCircuitSignatureINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceCircuitSignature) Lower(value []CircuitSignature) C.RustBuffer {
	return LowerIntoRustBuffer[[]CircuitSignature](c, value)
}

func (c FfiConverterSequenceCircuitSignature) LowerExternal(value []CircuitSignature) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]CircuitSignature](c, value))
}

func (c FfiConverterSequenceCircuitSignature) Write(writer io.Writer, value []CircuitSignature) {
	if len(value) > math.MaxInt32 {
		panic("[]CircuitSignature is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterCircuitSignatureINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceCircuitSignature struct {}

func (FfiDestroyerSequenceCircuitSignature) Destroy(sequence []CircuitSignature) {
	for _, value := range sequence {
		FfiDestroyerCircuitSignature{}.Destroy(value)	
	}
}


type FfiConverterSequenceCompactZswapOutput struct{}

var FfiConverterSequenceCompactZswapOutputINSTANCE = FfiConverterSequenceCompactZswapOutput{}

func (c FfiConverterSequenceCompactZswapOutput) Lift(rb RustBufferI) []CompactZswapOutput {
	return LiftFromRustBuffer[[]CompactZswapOutput](c, rb)
}

func (c FfiConverterSequenceCompactZswapOutput) Read(reader io.Reader) []CompactZswapOutput {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]CompactZswapOutput, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterCompactZswapOutputINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceCompactZswapOutput) Lower(value []CompactZswapOutput) C.RustBuffer {
	return LowerIntoRustBuffer[[]CompactZswapOutput](c, value)
}

func (c FfiConverterSequenceCompactZswapOutput) LowerExternal(value []CompactZswapOutput) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]CompactZswapOutput](c, value))
}

func (c FfiConverterSequenceCompactZswapOutput) Write(writer io.Writer, value []CompactZswapOutput) {
	if len(value) > math.MaxInt32 {
		panic("[]CompactZswapOutput is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterCompactZswapOutputINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceCompactZswapOutput struct {}

func (FfiDestroyerSequenceCompactZswapOutput) Destroy(sequence []CompactZswapOutput) {
	for _, value := range sequence {
		FfiDestroyerCompactZswapOutput{}.Destroy(value)	
	}
}


type FfiConverterSequenceDescriptorEntry struct{}

var FfiConverterSequenceDescriptorEntryINSTANCE = FfiConverterSequenceDescriptorEntry{}

func (c FfiConverterSequenceDescriptorEntry) Lift(rb RustBufferI) []DescriptorEntry {
	return LiftFromRustBuffer[[]DescriptorEntry](c, rb)
}

func (c FfiConverterSequenceDescriptorEntry) Read(reader io.Reader) []DescriptorEntry {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]DescriptorEntry, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterDescriptorEntryINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceDescriptorEntry) Lower(value []DescriptorEntry) C.RustBuffer {
	return LowerIntoRustBuffer[[]DescriptorEntry](c, value)
}

func (c FfiConverterSequenceDescriptorEntry) LowerExternal(value []DescriptorEntry) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]DescriptorEntry](c, value))
}

func (c FfiConverterSequenceDescriptorEntry) Write(writer io.Writer, value []DescriptorEntry) {
	if len(value) > math.MaxInt32 {
		panic("[]DescriptorEntry is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterDescriptorEntryINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceDescriptorEntry struct {}

func (FfiDestroyerSequenceDescriptorEntry) Destroy(sequence []DescriptorEntry) {
	for _, value := range sequence {
		FfiDestroyerDescriptorEntry{}.Destroy(value)	
	}
}


type FfiConverterSequenceLedgerFieldInfo struct{}

var FfiConverterSequenceLedgerFieldInfoINSTANCE = FfiConverterSequenceLedgerFieldInfo{}

func (c FfiConverterSequenceLedgerFieldInfo) Lift(rb RustBufferI) []LedgerFieldInfo {
	return LiftFromRustBuffer[[]LedgerFieldInfo](c, rb)
}

func (c FfiConverterSequenceLedgerFieldInfo) Read(reader io.Reader) []LedgerFieldInfo {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]LedgerFieldInfo, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterLedgerFieldInfoINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceLedgerFieldInfo) Lower(value []LedgerFieldInfo) C.RustBuffer {
	return LowerIntoRustBuffer[[]LedgerFieldInfo](c, value)
}

func (c FfiConverterSequenceLedgerFieldInfo) LowerExternal(value []LedgerFieldInfo) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]LedgerFieldInfo](c, value))
}

func (c FfiConverterSequenceLedgerFieldInfo) Write(writer io.Writer, value []LedgerFieldInfo) {
	if len(value) > math.MaxInt32 {
		panic("[]LedgerFieldInfo is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterLedgerFieldInfoINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceLedgerFieldInfo struct {}

func (FfiDestroyerSequenceLedgerFieldInfo) Destroy(sequence []LedgerFieldInfo) {
	for _, value := range sequence {
		FfiDestroyerLedgerFieldInfo{}.Destroy(value)	
	}
}


type FfiConverterSequenceMapEntry struct{}

var FfiConverterSequenceMapEntryINSTANCE = FfiConverterSequenceMapEntry{}

func (c FfiConverterSequenceMapEntry) Lift(rb RustBufferI) []MapEntry {
	return LiftFromRustBuffer[[]MapEntry](c, rb)
}

func (c FfiConverterSequenceMapEntry) Read(reader io.Reader) []MapEntry {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]MapEntry, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterMapEntryINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceMapEntry) Lower(value []MapEntry) C.RustBuffer {
	return LowerIntoRustBuffer[[]MapEntry](c, value)
}

func (c FfiConverterSequenceMapEntry) LowerExternal(value []MapEntry) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]MapEntry](c, value))
}

func (c FfiConverterSequenceMapEntry) Write(writer io.Writer, value []MapEntry) {
	if len(value) > math.MaxInt32 {
		panic("[]MapEntry is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterMapEntryINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceMapEntry struct {}

func (FfiDestroyerSequenceMapEntry) Destroy(sequence []MapEntry) {
	for _, value := range sequence {
		FfiDestroyerMapEntry{}.Destroy(value)	
	}
}


type FfiConverterSequenceMapEntryAtoms struct{}

var FfiConverterSequenceMapEntryAtomsINSTANCE = FfiConverterSequenceMapEntryAtoms{}

func (c FfiConverterSequenceMapEntryAtoms) Lift(rb RustBufferI) []MapEntryAtoms {
	return LiftFromRustBuffer[[]MapEntryAtoms](c, rb)
}

func (c FfiConverterSequenceMapEntryAtoms) Read(reader io.Reader) []MapEntryAtoms {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]MapEntryAtoms, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterMapEntryAtomsINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceMapEntryAtoms) Lower(value []MapEntryAtoms) C.RustBuffer {
	return LowerIntoRustBuffer[[]MapEntryAtoms](c, value)
}

func (c FfiConverterSequenceMapEntryAtoms) LowerExternal(value []MapEntryAtoms) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]MapEntryAtoms](c, value))
}

func (c FfiConverterSequenceMapEntryAtoms) Write(writer io.Writer, value []MapEntryAtoms) {
	if len(value) > math.MaxInt32 {
		panic("[]MapEntryAtoms is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterMapEntryAtomsINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceMapEntryAtoms struct {}

func (FfiDestroyerSequenceMapEntryAtoms) Destroy(sequence []MapEntryAtoms) {
	for _, value := range sequence {
		FfiDestroyerMapEntryAtoms{}.Destroy(value)	
	}
}


type FfiConverterSequenceMerkleTreePathEntry struct{}

var FfiConverterSequenceMerkleTreePathEntryINSTANCE = FfiConverterSequenceMerkleTreePathEntry{}

func (c FfiConverterSequenceMerkleTreePathEntry) Lift(rb RustBufferI) []MerkleTreePathEntry {
	return LiftFromRustBuffer[[]MerkleTreePathEntry](c, rb)
}

func (c FfiConverterSequenceMerkleTreePathEntry) Read(reader io.Reader) []MerkleTreePathEntry {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]MerkleTreePathEntry, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterMerkleTreePathEntryINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceMerkleTreePathEntry) Lower(value []MerkleTreePathEntry) C.RustBuffer {
	return LowerIntoRustBuffer[[]MerkleTreePathEntry](c, value)
}

func (c FfiConverterSequenceMerkleTreePathEntry) LowerExternal(value []MerkleTreePathEntry) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]MerkleTreePathEntry](c, value))
}

func (c FfiConverterSequenceMerkleTreePathEntry) Write(writer io.Writer, value []MerkleTreePathEntry) {
	if len(value) > math.MaxInt32 {
		panic("[]MerkleTreePathEntry is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterMerkleTreePathEntryINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceMerkleTreePathEntry struct {}

func (FfiDestroyerSequenceMerkleTreePathEntry) Destroy(sequence []MerkleTreePathEntry) {
	for _, value := range sequence {
		FfiDestroyerMerkleTreePathEntry{}.Destroy(value)	
	}
}


type FfiConverterSequenceMerkleTreeSnapshot struct{}

var FfiConverterSequenceMerkleTreeSnapshotINSTANCE = FfiConverterSequenceMerkleTreeSnapshot{}

func (c FfiConverterSequenceMerkleTreeSnapshot) Lift(rb RustBufferI) []MerkleTreeSnapshot {
	return LiftFromRustBuffer[[]MerkleTreeSnapshot](c, rb)
}

func (c FfiConverterSequenceMerkleTreeSnapshot) Read(reader io.Reader) []MerkleTreeSnapshot {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]MerkleTreeSnapshot, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterMerkleTreeSnapshotINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceMerkleTreeSnapshot) Lower(value []MerkleTreeSnapshot) C.RustBuffer {
	return LowerIntoRustBuffer[[]MerkleTreeSnapshot](c, value)
}

func (c FfiConverterSequenceMerkleTreeSnapshot) LowerExternal(value []MerkleTreeSnapshot) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]MerkleTreeSnapshot](c, value))
}

func (c FfiConverterSequenceMerkleTreeSnapshot) Write(writer io.Writer, value []MerkleTreeSnapshot) {
	if len(value) > math.MaxInt32 {
		panic("[]MerkleTreeSnapshot is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterMerkleTreeSnapshotINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceMerkleTreeSnapshot struct {}

func (FfiDestroyerSequenceMerkleTreeSnapshot) Destroy(sequence []MerkleTreeSnapshot) {
	for _, value := range sequence {
		FfiDestroyerMerkleTreeSnapshot{}.Destroy(value)	
	}
}


type FfiConverterSequenceNativeSignature struct{}

var FfiConverterSequenceNativeSignatureINSTANCE = FfiConverterSequenceNativeSignature{}

func (c FfiConverterSequenceNativeSignature) Lift(rb RustBufferI) []NativeSignature {
	return LiftFromRustBuffer[[]NativeSignature](c, rb)
}

func (c FfiConverterSequenceNativeSignature) Read(reader io.Reader) []NativeSignature {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]NativeSignature, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterNativeSignatureINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceNativeSignature) Lower(value []NativeSignature) C.RustBuffer {
	return LowerIntoRustBuffer[[]NativeSignature](c, value)
}

func (c FfiConverterSequenceNativeSignature) LowerExternal(value []NativeSignature) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]NativeSignature](c, value))
}

func (c FfiConverterSequenceNativeSignature) Write(writer io.Writer, value []NativeSignature) {
	if len(value) > math.MaxInt32 {
		panic("[]NativeSignature is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterNativeSignatureINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceNativeSignature struct {}

func (FfiDestroyerSequenceNativeSignature) Destroy(sequence []NativeSignature) {
	for _, value := range sequence {
		FfiDestroyerNativeSignature{}.Destroy(value)	
	}
}


type FfiConverterSequenceRuntimeValueEntry struct{}

var FfiConverterSequenceRuntimeValueEntryINSTANCE = FfiConverterSequenceRuntimeValueEntry{}

func (c FfiConverterSequenceRuntimeValueEntry) Lift(rb RustBufferI) []RuntimeValueEntry {
	return LiftFromRustBuffer[[]RuntimeValueEntry](c, rb)
}

func (c FfiConverterSequenceRuntimeValueEntry) Read(reader io.Reader) []RuntimeValueEntry {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]RuntimeValueEntry, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterRuntimeValueEntryINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceRuntimeValueEntry) Lower(value []RuntimeValueEntry) C.RustBuffer {
	return LowerIntoRustBuffer[[]RuntimeValueEntry](c, value)
}

func (c FfiConverterSequenceRuntimeValueEntry) LowerExternal(value []RuntimeValueEntry) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]RuntimeValueEntry](c, value))
}

func (c FfiConverterSequenceRuntimeValueEntry) Write(writer io.Writer, value []RuntimeValueEntry) {
	if len(value) > math.MaxInt32 {
		panic("[]RuntimeValueEntry is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterRuntimeValueEntryINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceRuntimeValueEntry struct {}

func (FfiDestroyerSequenceRuntimeValueEntry) Destroy(sequence []RuntimeValueEntry) {
	for _, value := range sequence {
		FfiDestroyerRuntimeValueEntry{}.Destroy(value)	
	}
}


type FfiConverterSequenceWitnessSignature struct{}

var FfiConverterSequenceWitnessSignatureINSTANCE = FfiConverterSequenceWitnessSignature{}

func (c FfiConverterSequenceWitnessSignature) Lift(rb RustBufferI) []WitnessSignature {
	return LiftFromRustBuffer[[]WitnessSignature](c, rb)
}

func (c FfiConverterSequenceWitnessSignature) Read(reader io.Reader) []WitnessSignature {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]WitnessSignature, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterWitnessSignatureINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceWitnessSignature) Lower(value []WitnessSignature) C.RustBuffer {
	return LowerIntoRustBuffer[[]WitnessSignature](c, value)
}

func (c FfiConverterSequenceWitnessSignature) LowerExternal(value []WitnessSignature) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]WitnessSignature](c, value))
}

func (c FfiConverterSequenceWitnessSignature) Write(writer io.Writer, value []WitnessSignature) {
	if len(value) > math.MaxInt32 {
		panic("[]WitnessSignature is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterWitnessSignatureINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceWitnessSignature struct {}

func (FfiDestroyerSequenceWitnessSignature) Destroy(sequence []WitnessSignature) {
	for _, value := range sequence {
		FfiDestroyerWitnessSignature{}.Destroy(value)	
	}
}


type FfiConverterSequenceRuntimeValue struct{}

var FfiConverterSequenceRuntimeValueINSTANCE = FfiConverterSequenceRuntimeValue{}

func (c FfiConverterSequenceRuntimeValue) Lift(rb RustBufferI) []RuntimeValue {
	return LiftFromRustBuffer[[]RuntimeValue](c, rb)
}

func (c FfiConverterSequenceRuntimeValue) Read(reader io.Reader) []RuntimeValue {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]RuntimeValue, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterRuntimeValueINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceRuntimeValue) Lower(value []RuntimeValue) C.RustBuffer {
	return LowerIntoRustBuffer[[]RuntimeValue](c, value)
}

func (c FfiConverterSequenceRuntimeValue) LowerExternal(value []RuntimeValue) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]RuntimeValue](c, value))
}

func (c FfiConverterSequenceRuntimeValue) Write(writer io.Writer, value []RuntimeValue) {
	if len(value) > math.MaxInt32 {
		panic("[]RuntimeValue is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterRuntimeValueINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceRuntimeValue struct {}

func (FfiDestroyerSequenceRuntimeValue) Destroy(sequence []RuntimeValue) {
	for _, value := range sequence {
		FfiDestroyerRuntimeValue{}.Destroy(value)	
	}
}


type FfiConverterMapStringBytes struct {}

var FfiConverterMapStringBytesINSTANCE = FfiConverterMapStringBytes{}

func (c FfiConverterMapStringBytes) Lift(rb RustBufferI) map[string][]byte {
	return LiftFromRustBuffer[map[string][]byte](c, rb)
}

func (_ FfiConverterMapStringBytes) Read(reader io.Reader) map[string][]byte {
	result := make(map[string][]byte)
	length := readInt32(reader)
	for i := int32(0); i < length; i++ {
		key := FfiConverterStringINSTANCE.Read(reader)
		value := FfiConverterBytesINSTANCE.Read(reader)
		result[key] = value
	}
	return result
}

func (c FfiConverterMapStringBytes) Lower(value map[string][]byte) C.RustBuffer {
	return LowerIntoRustBuffer[map[string][]byte](c, value)
}

func (c FfiConverterMapStringBytes) LowerExternal(value map[string][]byte) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[map[string][]byte](c, value))
}

func (_ FfiConverterMapStringBytes) Write(writer io.Writer, mapValue map[string][]byte) {
	if len(mapValue) > math.MaxInt32 {
		panic("map[string][]byte is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(mapValue)))
	for key, value := range mapValue {
		FfiConverterStringINSTANCE.Write(writer, key)
		FfiConverterBytesINSTANCE.Write(writer, value)
	}
}

type FfiDestroyerMapStringBytes struct {}

func (_ FfiDestroyerMapStringBytes) Destroy(mapValue map[string][]byte) {
	for key, value := range mapValue {
		FfiDestroyerString{}.Destroy(key)
		FfiDestroyerBytes{}.Destroy(value)	
	}
}


const (
	uniffiRustFuturePollReady      int8 = 0
	uniffiRustFuturePollMaybeReady int8 = 1
)

type rustFuturePollFunc func(C.uint64_t, C.UniffiRustFutureContinuationCallback, C.uint64_t)
type rustFutureCompleteFunc[T any] func(C.uint64_t, *C.RustCallStatus) T
type rustFutureFreeFunc func(C.uint64_t)

//export moonproof_runtime_ffi_uniffiFutureContinuationCallback
func moonproof_runtime_ffi_uniffiFutureContinuationCallback(data C.uint64_t, pollResult C.int8_t) {
	h := cgo.Handle(uintptr(data))
	waiter := h.Value().(chan int8)
	waiter <- int8(pollResult)
}

func uniffiRustCallAsync[E any, T any, F any](
	errConverter BufReader[E],
	completeFunc rustFutureCompleteFunc[F],
	liftFunc func(F) T,
	rustFuture C.uint64_t,
	pollFunc rustFuturePollFunc,
	freeFunc rustFutureFreeFunc,
) (T, E) {
	defer freeFunc(rustFuture)

	pollResult := int8(-1)
	waiter := make(chan int8, 1)

	chanHandle := cgo.NewHandle(waiter)
	defer chanHandle.Delete()

	for pollResult != uniffiRustFuturePollReady {
		pollFunc(
			rustFuture,
			(C.UniffiRustFutureContinuationCallback)(C.moonproof_runtime_ffi_uniffiFutureContinuationCallback),
			C.uint64_t(chanHandle),
		)
		pollResult = <-waiter
	}

	var goValue T
	ffiValue, err := rustCallWithError(errConverter, func(status *C.RustCallStatus) F {
		return completeFunc(rustFuture, status)
	})
	if value := reflect.ValueOf(err); value.IsValid() && !value.IsZero() {
		return goValue, err
	}
	return liftFunc(ffiValue), err
}

//export moonproof_runtime_ffi_uniffiFreeGorutine
func moonproof_runtime_ffi_uniffiFreeGorutine(data C.uint64_t) {
	handle := cgo.Handle(uintptr(data))
	defer handle.Delete()

	guard := handle.Value().(chan struct{})
	guard <- struct{}{}
}

// Cargo `CARGO_PKG_VERSION` of `moonproof-runtime-ffi`.
func MoonproofRuntimeFfiVersion() string {
	return FfiConverterStringINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_moonproof_runtime_ffi_version(_uniffiStatus),
	}
	}))
}

// Attach per-circuit verifier keys before exposing the executable to
// other code. UniFFI Objects are Arc-shared and don't admit mutable
// methods; this is a free fn that consumes a fresh Arc and returns a
// new one with the keys attached.
func IrExecutableWithVerifierKeys(executable *IrExecutable, keys map[string][]byte) (*IrExecutable, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) C.uint64_t {
		return C.uniffi_moonproof_runtime_ffi_fn_func_ir_executable_with_verifier_keys(FfiConverterIrExecutableINSTANCE.Lower(executable), FfiConverterMapStringBytesINSTANCE.Lower(keys),_uniffiStatus)
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue *IrExecutable
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterIrExecutableINSTANCE.Lift(_uniffiRV), nil
		}
}

// Pull the cell at `index` from the contract's root state array as a
// [`StateValueHandle`] for downstream walking.
func FieldAt(state *ContractStateHandle, index uint32) (*StateValueHandle, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) C.uint64_t {
		return C.uniffi_moonproof_runtime_ffi_fn_func_field_at(FfiConverterContractStateHandleINSTANCE.Lower(state), FfiConverterUint32INSTANCE.Lower(index),_uniffiStatus)
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue *StateValueHandle
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterStateValueHandleINSTANCE.Lift(_uniffiRV), nil
		}
}

// Project an [`AtomBuffer`] through the descriptor walker for display
// purposes.
func ProjectAtomsAsJson(descriptorJson string, buf AtomBuffer) (RuntimeValue, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_project_atoms_as_json(FfiConverterStringINSTANCE.Lower(descriptorJson), FfiConverterAtomBufferINSTANCE.Lower(buf),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue RuntimeValue
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterRuntimeValueINSTANCE.Lift(_uniffiRV), nil
		}
}

// Top-level kind tag for a JSON-encoded `TypeDescriptor`. One of:
// `"Boolean"`, `"Field"`, `"Uint"`, `"Bytes"`, `"Opaque"`, `"Vector"`,
// `"Tuple"`, `"Struct"`, `"Enum"`, `"Alias"`, `"Contract"`, `"Cell"`,
// `"Counter"`, `"Map"`, `"Set"`, `"List"`, `"MerkleTree"`,
// `"HistoricMerkleTree"`.
func TypeDescriptorKind(typeJson string) (string, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_type_descriptor_kind(FfiConverterStringINSTANCE.Lower(typeJson),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue string
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterStringINSTANCE.Lift(_uniffiRV), nil
		}
}

// Name field for descriptor variants that have one (`Struct`, `Enum`,
// `Alias`, `Contract`, `Opaque`'s `tsType`). `None` for unnamed
// kinds.
func TypeDescriptorName(typeJson string) (*string, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_type_descriptor_name(FfiConverterStringINSTANCE.Lower(typeJson),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue *string
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterOptionalStringINSTANCE.Lift(_uniffiRV), nil
		}
}

// Encode a `ContractAddress` (as tagged-serialize bytes) to its
// canonical hex form.
func AddressToHex(addressBytes []byte) (string, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_address_to_hex(FfiConverterBytesINSTANCE.Lower(addressBytes),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue string
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterStringINSTANCE.Lift(_uniffiRV), nil
		}
}

// Encode a `ContractAddress` directly from its 32 raw bytes.
func ContractAddressToHex(addressBytes []byte) (string, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_contract_address_to_hex(FfiConverterBytesINSTANCE.Lower(addressBytes),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue string
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterStringINSTANCE.Lift(_uniffiRV), nil
		}
}

// Parse a 64-hex-char address into the raw 32 bytes.
func DecodeContractAddress(hexStr string) ([]byte, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_decode_contract_address(FfiConverterStringINSTANCE.Lower(hexStr),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []byte
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterBytesINSTANCE.Lift(_uniffiRV), nil
		}
}

// Decode a hex-encoded `ContractState<InMemoryDB>` into its canonical
// tagged-serialize bytes (re-serialised through the round-trip so
// invalid bytes surface as a clean error).
func DecodeContractStateHex(stateHex string) ([]byte, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_decode_contract_state_hex(FfiConverterStringINSTANCE.Lower(stateHex),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []byte
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterBytesINSTANCE.Lift(_uniffiRV), nil
		}
}

// Encode tagged-serialized `ContractState<InMemoryDB>` bytes as the
// hex form the indexer's `contractAction.state` field uses.
func EncodeContractStateHex(stateBytes []byte) (string, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_encode_contract_state_hex(FfiConverterBytesINSTANCE.Lower(stateBytes),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue string
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterStringINSTANCE.Lift(_uniffiRV), nil
		}
}

// Reconstruct an `AlignedValue` from an [`AtomBuffer`]; returns the
// tagged-serialize bytes.
func AtomBufferToAligned(descriptorJson string, buf AtomBuffer) ([]byte, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_atom_buffer_to_aligned(FfiConverterStringINSTANCE.Lower(descriptorJson), FfiConverterAtomBufferINSTANCE.Lower(buf),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []byte
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterBytesINSTANCE.Lift(_uniffiRV), nil
		}
}

// Decode a tagged-serialized `AlignedValue` back into a
// [`RuntimeValue`] under the typed descriptor.
func DecodeAlignedValueFull(descriptorJson string, alignedValueBytes []byte) (RuntimeValue, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_decode_aligned_value_full(FfiConverterStringINSTANCE.Lower(descriptorJson), FfiConverterBytesINSTANCE.Lower(alignedValueBytes),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue RuntimeValue
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterRuntimeValueINSTANCE.Lift(_uniffiRV), nil
		}
}

// Encode a boolean.
func EncodeBool(value RuntimeValue) ([]byte, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_encode_bool(FfiConverterRuntimeValueINSTANCE.Lower(value),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []byte
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterBytesINSTANCE.Lift(_uniffiRV), nil
		}
}

// Encode a fixed-length `Bytes<N>` value.
func EncodeBytes(length uint32, value RuntimeValue) ([]byte, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_encode_bytes(FfiConverterUint32INSTANCE.Lower(length), FfiConverterRuntimeValueINSTANCE.Lower(value),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []byte
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterBytesINSTANCE.Lift(_uniffiRV), nil
		}
}

// Encode the IR's "default value" for the descriptor.
func EncodeDefault(descriptorJson string) ([]byte, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_encode_default(FfiConverterStringINSTANCE.Lower(descriptorJson),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []byte
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterBytesINSTANCE.Lift(_uniffiRV), nil
		}
}

// Encode a `Field` (32-byte BLS scalar).
func EncodeField(value RuntimeValue) ([]byte, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_encode_field(FfiConverterRuntimeValueINSTANCE.Lower(value),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []byte
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterBytesINSTANCE.Lift(_uniffiRV), nil
		}
}

// Encode a [`RuntimeValue`] under the typed descriptor into the
// canonical `AlignedValue` shape. Result is the tagged-serialize
// bytes.
func EncodeLiteral(descriptorJson string, value RuntimeValue) ([]byte, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_encode_literal(FfiConverterStringINSTANCE.Lower(descriptorJson), FfiConverterRuntimeValueINSTANCE.Lower(value),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []byte
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterBytesINSTANCE.Lift(_uniffiRV), nil
		}
}

// Encode an unsigned integer under a `Uint` descriptor's `maxval`.
// `maxval_decimal` is the decimal-string repr of the IR's `IntLit`
// upper bound (e.g. `"65535"` for a `Uint<0..65535>`).
func EncodeUint(maxvalDecimal string, value RuntimeValue) ([]byte, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_encode_uint(FfiConverterStringINSTANCE.Lower(maxvalDecimal), FfiConverterRuntimeValueINSTANCE.Lower(value),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []byte
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterBytesINSTANCE.Lift(_uniffiRV), nil
		}
}

// Project a `RuntimeValue::Int` (or numeric string) into a `u128`
// rendered as a decimal string.
func JsonAsU128(value RuntimeValue) (string, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_json_as_u128(FfiConverterRuntimeValueINSTANCE.Lower(value),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue string
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterStringINSTANCE.Lift(_uniffiRV), nil
		}
}

// Walk a `Cell<T>` snapshot — typed by the inline descriptor.
func WalkCell(descriptorJson string, buf AtomBuffer) (RuntimeValue, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_walk_cell(FfiConverterStringINSTANCE.Lower(descriptorJson), FfiConverterAtomBufferINSTANCE.Lower(buf),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue RuntimeValue
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterRuntimeValueINSTANCE.Lift(_uniffiRV), nil
		}
}

// Walk a `Counter` snapshot — always 8-byte unsigned.
func WalkCounter(buf AtomBuffer) (RuntimeValue, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_walk_counter(FfiConverterAtomBufferINSTANCE.Lower(buf),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue RuntimeValue
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterRuntimeValueINSTANCE.Lift(_uniffiRV), nil
		}
}

// Walk a `HistoricMerkleTree<depth, T>` snapshot.
func WalkHistoricMerkleTree(snap HistoricMerkleTreeSnapshot) RuntimeValue {
	return FfiConverterRuntimeValueINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_walk_historic_merkle_tree(FfiConverterHistoricMerkleTreeSnapshotINSTANCE.Lower(snap),_uniffiStatus),
	}
	}))
}

// Walk a `List<T>` snapshot.
func WalkList(descriptorJson string, entries []AtomBuffer) ([]RuntimeValue, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_walk_list(FfiConverterStringINSTANCE.Lower(descriptorJson), FfiConverterSequenceAtomBufferINSTANCE.Lower(entries),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []RuntimeValue
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterSequenceRuntimeValueINSTANCE.Lift(_uniffiRV), nil
		}
}

// Walk a `Map<K, V>` snapshot. Empty value buffer (the on-chain
// `Set<T>` = `Map<T, Null>` pattern) decodes as `Null`.
func WalkMap(keyDescriptorJson string, valueDescriptorJson string, entries []MapEntryAtoms) ([]MapEntry, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_walk_map(FfiConverterStringINSTANCE.Lower(keyDescriptorJson), FfiConverterStringINSTANCE.Lower(valueDescriptorJson), FfiConverterSequenceMapEntryAtomsINSTANCE.Lower(entries),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []MapEntry
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterSequenceMapEntryINSTANCE.Lift(_uniffiRV), nil
		}
}

// Walk a `MerkleTree<depth, T>` snapshot.
func WalkMerkleTree(snap MerkleTreeSnapshot) RuntimeValue {
	return FfiConverterRuntimeValueINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_walk_merkle_tree(FfiConverterMerkleTreeSnapshotINSTANCE.Lower(snap),_uniffiStatus),
	}
	}))
}

// Walk a `Set<T>` snapshot.
func WalkSet(descriptorJson string, entries []AtomBuffer) ([]RuntimeValue, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_walk_set(FfiConverterStringINSTANCE.Lower(descriptorJson), FfiConverterSequenceAtomBufferINSTANCE.Lower(entries),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue []RuntimeValue
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterSequenceRuntimeValueINSTANCE.Lift(_uniffiRV), nil
		}
}

// Empty zswap local state pinned to `coin_public_key_bytes` (32 raw
// bytes). Mirrors `CompactZswapLocalState::empty(coin_public_key)`.
func EmptyCompactZswapLocalState(coinPublicKeyBytes []byte) (CompactZswapLocalState, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*RuntimeError](FfiConverterRuntimeError{},func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer {
		inner: C.uniffi_moonproof_runtime_ffi_fn_func_empty_compact_zswap_local_state(FfiConverterBytesINSTANCE.Lower(coinPublicKeyBytes),_uniffiStatus),
	}
	})
		if _uniffiErr != nil {
			var _uniffiDefaultValue CompactZswapLocalState
			return _uniffiDefaultValue, _uniffiErr
		} else {
			return FfiConverterCompactZswapLocalStateINSTANCE.Lift(_uniffiRV), nil
		}
}

