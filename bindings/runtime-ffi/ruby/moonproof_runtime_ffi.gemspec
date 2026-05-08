Gem::Specification.new do |spec|
  spec.name        = "moonproof_runtime_ffi"
  spec.version     = "0.1.0"
  spec.summary     = "UniFFI bindings for moonproof-runtime"
  spec.description = "Generated host-language bindings — IR-driven contract executor, RuntimeValue marshaling, ContractStateHandle ledger readers."
  spec.authors     = ["Salama Ashoush"]
  spec.license     = "MIT"
  spec.required_ruby_version = ">= 3.2"

  spec.files = Dir["lib/**/*"]
  spec.require_paths = ["lib"]

  spec.add_dependency "ffi", "~> 1.16"
end
