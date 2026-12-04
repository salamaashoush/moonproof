(program
  (type-descriptors (%descriptor.29 (tunsigned 18446744073709551615))
    (%descriptor.30 (tunsigned 65535))
    (%descriptor.31 (tboolean)) (%descriptor.32 (tbytes 32))
    (%descriptor.33
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tbytes 32))))
    (%descriptor.34
      (tunsigned 340282366920938463463374607431768211455))
    (%descriptor.35
      (tstruct ContractAddress (bytes (tbytes 32))))
    (%descriptor.36 (tstruct UserAddress (bytes (tbytes 32))))
    (%descriptor.37
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ContractAddress (bytes (tbytes 32))))
        (right (tstruct UserAddress (bytes (tbytes 32))))))
    (%descriptor.38
      (tstruct
        Maybe
        (is_some (tboolean))
        (value
          (tstruct
            Either
            (is_left (tboolean))
            (left (tstruct ContractAddress (bytes (tbytes 32))))
            (right (tstruct UserAddress (bytes (tbytes 32))))))))
    (%descriptor.39 (tunsigned 255))
    (%descriptor.40 (tunsigned 4294967295)))
  (kernel-declaration (%kernel.4 () (Kernel)))
  (public-ledger-declaration
    ((%firstNonce.0
       (0)
       (__compact_Cell (tunsigned 18446744073709551615)))
      (%unlockAt.3
        (1)
        (__compact_Cell (tunsigned 18446744073709551615)))
      (%opened.2 (2) (Counter)))
    (constructor
      ((%at.10 (tunsigned 18446744073709551615)))
      (seq (seq (const
                  (%tmp.11 (tunsigned 18446744073709551615))
                  (call %nextNonce.9))
                (public-ledger %firstNonce.0 (0) write %tmp.11))
           (public-ledger %unlockAt.3 (1) write %at.10)
           (tuple))))
  (circuit
    %blockTimeLt.5
    ((%time.6 (tunsigned 18446744073709551615)))
    (tboolean)
    (public-ledger %kernel.4 () blockTimeLessThan %time.6))
  (circuit
    %blockTimeGte.7
    ((%time.8 (tunsigned 18446744073709551615)))
    (tboolean)
    (not (call %blockTimeLt.5 %time.8)))
  (witness %nextNonce.9 () (tunsigned 18446744073709551615))
  (circuit
    %open.1
    ()
    (ttuple)
    (seq (assert
           (call %blockTimeGte.7 (public-ledger %unlockAt.3 (1) read))
           "still locked")
         (seq (const
                (%tmp.12 (tunsigned 65535))
                (safe-cast (tunsigned 65535) (tunsigned 1) 1))
              (public-ledger %opened.2 (2) increment %tmp.12))
         (tuple))))
