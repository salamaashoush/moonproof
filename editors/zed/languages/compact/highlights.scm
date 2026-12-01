; Comments
(comment) @comment

; Keywords
[
  "pragma"
  "import"
  "export"
  "module"
  "include"
  "ledger"
  "circuit"
  "witness"
  "contract"
  "struct"
  "enum"
  "type"
  "new"
  "constructor"
  "prefix"
  "from"
  "return"
  "if"
  "else"
  "for"
  "of"
  "assert"
  "const"
  "default"
  "map"
  "fold"
  "slice"
  "disclose"
  "emit"
  "implements"
  "pad"
] @keyword

(pure) @keyword
(sealed) @keyword

; Operators
[
  "="
  "+="
  "-="
  "+"
  "-"
  "*"
  ":"
  "."
  "as"
  "=>"
  "?"
  ".."
  "..."
] @operator

(equals) @operator
(not_equals) @operator
(greater_than) @operator
(less_than) @operator
(greater_than_or_equal) @operator
(less_than_or_equal) @operator
(not) @operator
(and) @operator
(or) @operator

; Identifiers
(id) @variable
(module_name) @type
(function_name) @function
(struct_name) @type
(enum_name) @type
(type_name) @type
(contract_name) @type
(tvar_name) @type

; Types
(tref (id) @type)
[
  "Boolean"
  "Field"
  "Uint"
  "Bytes"
  "Opaque"
  "Vector"
] @type.builtin

; Literals
(nat) @number
(str) @string
(file) @string
(version) @constant
[
  "true"
  "false"
] @boolean

; Punctuation
[
  ";"
  ","
] @punctuation.delimiter

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
  "<"
  ">"
] @punctuation.bracket

; Declarations & Fields
(pragma (id) @property)
(import_name (id) @type)
(import_element (id) @variable)
(import_element alias: (id) @variable)
(struct_named_field_initializer (id) @property)
(pattern_struct_elt (id) @property)

; Functions & Method calls
(cdefn (function_name) @function)
(wdecl (function_name) @function)
(ecdecl_circuit (id) @function)
(fun (id) @function)
(member_access_expr member: (id) @function.method)
