(program
  (type-descriptors (%descriptor.6 (tunsigned 65535))
    (%descriptor.7 (tunsigned 18446744073709551615))
    (%descriptor.8 (tboolean)) (%descriptor.9 (tbytes 32))
    (%descriptor.10
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tbytes 32))))
    (%descriptor.11
      (tunsigned 340282366920938463463374607431768211455))
    (%descriptor.12
      (tstruct ContractAddress (bytes (tbytes 32))))
    (%descriptor.13 (tstruct UserAddress (bytes (tbytes 32))))
    (%descriptor.14
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ContractAddress (bytes (tbytes 32))))
        (right (tstruct UserAddress (bytes (tbytes 32))))))
    (%descriptor.15
      (tstruct
        Maybe
        (is_some (tboolean))
        (value
          (tstruct
            Either
            (is_left (tboolean))
            (left (tstruct ContractAddress (bytes (tbytes 32))))
            (right (tstruct UserAddress (bytes (tbytes 32))))))))
    (%descriptor.16 (tunsigned 255))
    (%descriptor.17 (tunsigned 4294967295)))
  (kernel-declaration (%kernel.2 () (Kernel)))
  (public-ledger-declaration
    ((%round.1 (0) (Counter)))
    (constructor () (tuple)))
  (circuit
    %increment.0
    ()
    (ttuple)
    (seq (seq (const
                (%tmp.3 (tunsigned 65535))
                (safe-cast (tunsigned 65535) (tunsigned 1) 1))
              (public-ledger %round.1 (0) increment %tmp.3))
         (tuple))))
