// Idiomatic Go SDK helpers layered on top of the generated UniFFI bindings
// in `moonproof.go`. Lives in the same `package moonproof` so callers get
// clean Go ergonomics (functional options, scoped Batch/WithSnapshot,
// Go 1.23+ iter.Seq2 streams, and RuntimeValue helpers) with zero extra imports.

package moonproof

import (
	"fmt"
	"iter"
	"math/big"
	"strconv"
)

// Load loads a compiled contract artifact from a `.compact` source, its
// `managed/<name>/` output directory, or `runtime-ir.cbor`.
func Load(path string) (*Artifact, error) {
	return LoadArtifact(path)
}

// RuntimeValue constructors.
func ValNull() RuntimeValue                { return RuntimeValueNull{} }
func ValBool(v bool) RuntimeValue          { return RuntimeValueBool{Value: v} }
func ValInt(v int64) RuntimeValue          { return RuntimeValueInt{Value: strconv.FormatInt(v, 10)} }
func ValUint(v uint64) RuntimeValue        { return RuntimeValueInt{Value: strconv.FormatUint(v, 10)} }
func ValBigInt(v *big.Int) RuntimeValue    { return RuntimeValueInt{Value: v.String()} }
func ValBytes(v []byte) RuntimeValue       { return RuntimeValueBytes{Value: v} }
func ValStr(v string) RuntimeValue         { return RuntimeValueStr{Value: v} }
func ValArray(v ...RuntimeValue) RuntimeValue {
	return RuntimeValueArray{Items: v}
}
func ValObject(entries map[string]RuntimeValue) RuntimeValue {
	out := make([]RuntimeValueEntry, 0, len(entries))
	for k, v := range entries {
		out = append(out, RuntimeValueEntry{Key: k, Value: v})
	}
	return RuntimeValueObject{Entries: out}
}

// RuntimeValue typed extractors.
func AsInt64(v RuntimeValue) (int64, error) {
	iv, ok := v.(RuntimeValueInt)
	if !ok {
		return 0, fmt.Errorf("expected RuntimeValueInt, got %T", v)
	}
	return strconv.ParseInt(iv.Value, 10, 64)
}

func AsUint64(v RuntimeValue) (uint64, error) {
	iv, ok := v.(RuntimeValueInt)
	if !ok {
		return 0, fmt.Errorf("expected RuntimeValueInt, got %T", v)
	}
	return strconv.ParseUint(iv.Value, 10, 64)
}

func AsBigInt(v RuntimeValue) (*big.Int, error) {
	iv, ok := v.(RuntimeValueInt)
	if !ok {
		return nil, fmt.Errorf("expected RuntimeValueInt, got %T", v)
	}
	n, ok := new(big.Int).SetString(iv.Value, 10)
	if !ok {
		return nil, fmt.Errorf("invalid integer payload %q", iv.Value)
	}
	return n, nil
}

func AsBool(v RuntimeValue) (bool, error) {
	bv, ok := v.(RuntimeValueBool)
	if !ok {
		return false, fmt.Errorf("expected RuntimeValueBool, got %T", v)
	}
	return bv.Value, nil
}

func AsString(v RuntimeValue) (string, error) {
	sv, ok := v.(RuntimeValueStr)
	if !ok {
		return "", fmt.Errorf("expected RuntimeValueStr, got %T", v)
	}
	return sv.Value, nil
}

func AsBytes(v RuntimeValue) ([]byte, error) {
	bv, ok := v.(RuntimeValueBytes)
	if !ok {
		return nil, fmt.Errorf("expected RuntimeValueBytes, got %T", v)
	}
	return bv.Value, nil
}

// DeployOption configures a contract deployment on a Chain.
type DeployOption func(*deployConfig)

type deployConfig struct {
	opts      DeployOptions
	witnesses *Witnesses
}

func WithAccount(name string) DeployOption {
	return func(c *deployConfig) { c.opts.Account = &name }
}

func WithArgs(args RuntimeValue) DeployOption {
	return func(c *deployConfig) { c.opts.Args = &args }
}

func WithPrivateState(ps RuntimeValue) DeployOption {
	return func(c *deployConfig) { c.opts.PrivateState = &ps }
}

func WithWitnesses(w Witnesses) DeployOption {
	return func(c *deployConfig) { c.witnesses = &w }
}

// DeployContract deploys a project contract declared in `moonproof.toml` with
// optional functional options.
func (c *Chain) DeployContract(name string, opts ...DeployOption) (*Contract, error) {
	if len(opts) == 0 {
		return c.DeploySync(name)
	}
	var cfg deployConfig
	for _, opt := range opts {
		opt(&cfg)
	}
	return c.DeployWithSync(name, cfg.opts, cfg.witnesses)
}

// DeployArtifactWithOptions deploys a loaded Artifact with optional functional options.
func (c *Chain) DeployArtifactWithOptions(artifact *Artifact, opts ...DeployOption) (*Contract, error) {
	if len(opts) == 0 {
		return c.DeployArtifactSync(artifact)
	}
	var cfg deployConfig
	for _, opt := range opts {
		opt(&cfg)
	}
	return c.DeployArtifactWithSync(artifact, cfg.opts, cfg.witnesses)
}

// Batch executes `fn` inside an atomic batch, committing on nil error and
// aborting on error or panic.
func (c *Chain) Batch(fn func(batchId uint64) error) (landed *LandedTx, err error) {
	batchId, err := c.BeginBatchSync()
	if err != nil {
		return nil, err
	}
	committed := false
	defer func() {
		if !committed {
			_ = c.AbortBatchSync(batchId)
		}
	}()
	if err := fn(batchId); err != nil {
		return nil, err
	}
	landed, err = c.CommitBatchSync(batchId)
	if err != nil {
		return nil, err
	}
	committed = true
	return landed, nil
}

// WithSnapshot saves a snapshot before running `fn` and always reverts when
// `fn` finishes.
func (c *Chain) WithSnapshot(fn func() error) error {
	snap, err := c.SnapshotSync()
	if err != nil {
		return err
	}
	defer func() { _ = c.RevertSync(snap) }()
	return fn()
}

// ReadInt reads an integer ledger field as int64.
func (c *Contract) ReadInt(field string) (int64, error) {
	v, err := c.ReadSync(field)
	if err != nil {
		return 0, err
	}
	return AsInt64(v)
}

// ReadBigInt reads an integer ledger field as *big.Int.
func (c *Contract) ReadBigInt(field string) (*big.Int, error) {
	v, err := c.ReadSync(field)
	if err != nil {
		return nil, err
	}
	return AsBigInt(v)
}

// IterBlocks adapts a BlockStream into a Go 1.23+ range iterator.
func IterBlocks(stream *BlockStream) iter.Seq2[*BlockTickRaw, error] {
	return func(yield func(*BlockTickRaw, error) bool) {
		for {
			item, err := stream.Next()
			if err != nil {
				yield(nil, err)
				return
			}
			if item == nil {
				return
			}
			if !yield(item, nil) {
				return
			}
		}
	}
}

// IterContractActions adapts a ContractActionStream into a Go 1.23+ range iterator.
func IterContractActions(stream *ContractActionStream) iter.Seq2[*ContractActionTickRaw, error] {
	return func(yield func(*ContractActionTickRaw, error) bool) {
		for {
			item, err := stream.Next()
			if err != nil {
				yield(nil, err)
				return
			}
			if item == nil {
				return
			}
			if !yield(item, nil) {
				return
			}
		}
	}
}

// IterSubmissions adapts a SubmissionStream into a Go 1.23+ range iterator.
func IterSubmissions(stream *SubmissionStream) iter.Seq2[*SubmissionEvent, error] {
	return func(yield func(*SubmissionEvent, error) bool) {
		for {
			item, err := stream.Next()
			if err != nil {
				yield(nil, err)
				return
			}
			if item == nil {
				return
			}
			if !yield(item, nil) {
				return
			}
		}
	}
}
