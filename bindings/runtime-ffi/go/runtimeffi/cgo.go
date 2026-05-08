package runtimeffi

// #cgo CFLAGS: -I${SRCDIR}
// #cgo LDFLAGS: -L${SRCDIR} -lmoonproof_runtime_ffi -Wl,-rpath,${SRCDIR}
import "C"
