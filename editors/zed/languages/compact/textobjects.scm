; Circuits & constructors (af / if in Vim mode)
(cdefn
  body: (block
    "{"
    (_)* @function.inside
    "}")) @function.around

(lconstructor
  body: (block
    "{"
    (_)* @function.inside
    "}")) @function.around

(wdecl) @function.around

; Modules, structs, enums, external contracts (ac / ic in Vim mode)
(mdefn
  "{"
  (_)* @class.inside
  "}") @class.around

(ecdecl
  "{"
  (_)* @class.inside
  "}") @class.around

(struct) @class.around

(enumdef
  "{"
  (_)* @class.inside
  "}") @class.around

; Comments (gc / ac)
(comment)+ @comment.around
