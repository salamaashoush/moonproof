; Gutter play button on every exported circuit (profile, test, privacy audit)
(
  (cdefn
    (export)
    id: (function_name) @run)
  (#set! tag compact-circuit)
)

; File-level gutter play button on the contract pragma (check, test, profile, audit, fmt)
(
  (pragma) @run
  (#set! tag compact-contract)
)
