(program
  (type-descriptors (%descriptor.9 (tunsigned 18446744073709551615))
    (%descriptor.10 (tunsigned 65535))
    (%descriptor.11 (tboolean)) (%descriptor.12 (tbytes 32))
    (%descriptor.13
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tbytes 32))))
    (%descriptor.14
      (tunsigned 340282366920938463463374607431768211455))
    (%descriptor.15
      (tstruct ContractAddress (bytes (tbytes 32))))
    (%descriptor.16 (tstruct UserAddress (bytes (tbytes 32))))
    (%descriptor.17
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ContractAddress (bytes (tbytes 32))))
        (right (tstruct UserAddress (bytes (tbytes 32))))))
    (%descriptor.18
      (tstruct
        Maybe
        (is_some (tboolean))
        (value
          (tstruct
            Either
            (is_left (tboolean))
            (left (tstruct ContractAddress (bytes (tbytes 32))))
            (right (tstruct UserAddress (bytes (tbytes 32))))))))
    (%descriptor.19 (tunsigned 255))
    (%descriptor.20 (tunsigned 4294967295)))
  (kernel-declaration (%kernel.2 () (Kernel)))
  (public-ledger-declaration
    ((%round.1 (0) (Counter)))
    (constructor () (tuple)))
  (witness %localCount.3 () (tunsigned 18446744073709551615))
  (circuit
    %incrementBy.0
    ((%amount.4 (tunsigned 65535)))
    (tunsigned 18446744073709551615)
    (seq (const
           (%#{observed oifaa97peeczwztj9bzrof2gc-0}.5
             (tunsigned 18446744073709551615))
           (call %localCount.3))
         (seq (public-ledger %round.1 (0) increment %amount.4)
              %#{observed oifaa97peeczwztj9bzrof2gc-0}.5))))
