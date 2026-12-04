(program
  (type-descriptors (%descriptor.24 (tbytes 32))
    (%descriptor.25
      (tstruct ContractAddress (bytes (tbytes 32))))
    (%descriptor.26 (tboolean))
    (%descriptor.27 (tstruct UserAddress (bytes (tbytes 32))))
    (%descriptor.28
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ContractAddress (bytes (tbytes 32))))
        (right (tstruct UserAddress (bytes (tbytes 32))))))
    (%descriptor.29
      (tstruct
        Maybe
        (is_some (tboolean))
        (value
          (tstruct
            Either
            (is_left (tboolean))
            (left (tstruct ContractAddress (bytes (tbytes 32))))
            (right (tstruct UserAddress (bytes (tbytes 32))))))))
    (%descriptor.30 (tunsigned 18446744073709551615))
    (%descriptor.31
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tbytes 32))))
    (%descriptor.32
      (tunsigned 340282366920938463463374607431768211455))
    (%descriptor.33 (tunsigned 255))
    (%descriptor.34 (tunsigned 4294967295)))
  (kernel-declaration (%kernel.1 () (Kernel)))
  (public-ledger-declaration
    ((%caller_handle.2
       (0)
       (__compact_Cell
         (tcontract
           Caller
           (capture
             #f
             ()
             (tstruct
               Maybe
               (is_some (tboolean))
               (value
                 (tstruct
                   Either
                   (is_left (tboolean))
                   (left (tstruct ContractAddress (bytes (tbytes 32))))
                   (right
                     (tstruct UserAddress (bytes (tbytes 32))))))))))))
    (constructor
      ((%c.3
         (tcontract
           Caller
           (capture
             #f
             ()
             (tstruct
               Maybe
               (is_some (tboolean))
               (value
                 (tstruct
                   Either
                   (is_left (tboolean))
                   (left (tstruct ContractAddress (bytes (tbytes 32))))
                   (right (tstruct UserAddress (bytes (tbytes 32)))))))))))
      (seq (public-ledger %caller_handle.2 (0) write %c.3)
           (tuple))))
  (circuit
    %forward.0
    ()
    (tstruct
      Maybe
      (is_some (tboolean))
      (value
        (tstruct
          Either
          (is_left (tboolean))
          (left (tstruct ContractAddress (bytes (tbytes 32))))
          (right (tstruct UserAddress (bytes (tbytes 32)))))))
    (contract-call
      capture
      ((public-ledger %caller_handle.2 (0) read)
        (tcontract
          Caller
          (capture
            #f
            ()
            (tstruct
              Maybe
              (is_some (tboolean))
              (value
                (tstruct
                  Either
                  (is_left (tboolean))
                  (left (tstruct ContractAddress (bytes (tbytes 32))))
                  (right
                    (tstruct UserAddress (bytes (tbytes 32)))))))))))))
