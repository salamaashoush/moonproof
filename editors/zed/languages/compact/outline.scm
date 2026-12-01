(mdefn
  "module" @context
  name: (module_name) @name) @item

(cdefn
  "circuit" @context
  id: (function_name) @name) @item

(wdecl
  "witness" @context
  id: (function_name) @name) @item

(ldecl
  "ledger" @context
  name: (id) @name) @item

(lconstructor
  "constructor" @name) @item

(ecdecl
  "contract" @context
  name: (contract_name) @name) @item

(ecdecl_circuit
  "circuit" @context
  id: (id) @name) @item

(struct
  "struct" @context
  name: (struct_name) @name) @item

(enumdef
  "enum" @context
  name: (enum_name) @name) @item

(type_alias_declaration
  "type" @context
  name: (type_name) @name) @item
