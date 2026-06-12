package moonproof

// #cgo CFLAGS: -I${SRCDIR}
// #cgo LDFLAGS: -L${SRCDIR} -lmoonproof_ffi -Wl,-rpath,${SRCDIR}
import "C"
