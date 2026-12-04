Gem::Specification.new do |spec|
  spec.name        = "moonproof"
  spec.version     = "0.2.2"
  spec.summary     = "UniFFI bindings for Moonproof"
  spec.description = "Generated host-language bindings — IR-driven contract executor, RuntimeValue marshaling, ContractStateHandle ledger readers."
  spec.authors     = ["Salama Ashoush"]
  spec.license     = "MIT"
  spec.homepage    = "https://github.com/salamaashoush/moonproof"
  spec.required_ruby_version = ">= 3.2"
  # The *-linux-gnu platforms are matched only from this version on;
  # older RubyGems would hand a glibc gem to a musl host.
  spec.required_rubygems_version = ">= 3.3.22"

  # Each released gem bundles one platform's cdylib, so it is built once
  # per platform with MOONPROOF_GEM_PLATFORM set (see
  # .github/workflows/publish-ffi.yml). Unset, as for a Bundler `path:`
  # source, the gem is whatever the local checkout generated.
  spec.platform = ENV["MOONPROOF_GEM_PLATFORM"] if ENV["MOONPROOF_GEM_PLATFORM"]

  spec.files = Dir["lib/**/*"]
  spec.require_paths = ["lib"]

  spec.add_dependency "ffi", "~> 1.16"
end
