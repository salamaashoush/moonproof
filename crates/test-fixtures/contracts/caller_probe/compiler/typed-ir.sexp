(program
  (type-descriptors (%descriptor.21 (tboolean)) (%descriptor.22 (tbytes 32))
    (%descriptor.23
      (tstruct ContractAddress (bytes (tbytes 32))))
    (%descriptor.24 (tstruct UserAddress (bytes (tbytes 32))))
    (%descriptor.25
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ContractAddress (bytes (tbytes 32))))
        (right (tstruct UserAddress (bytes (tbytes 32))))))
    (%descriptor.26
      (tstruct
        Maybe
        (is_some (tboolean))
        (value
          (tstruct
            Either
            (is_left (tboolean))
            (left (tstruct ContractAddress (bytes (tbytes 32))))
            (right (tstruct UserAddress (bytes (tbytes 32))))))))
    (%descriptor.27 (tunsigned 18446744073709551615))
    (%descriptor.28
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tbytes 32))))
    (%descriptor.29
      (tunsigned 340282366920938463463374607431768211455))
    (%descriptor.30 (tunsigned 255))
    (%descriptor.31 (tunsigned 4294967295)))
  (kernel-declaration (%kernel.3 () (Kernel)))
  (public-ledger-declaration
    ((%last_caller.2
       (0)
       (__compact_Cell
         (tstruct
           Maybe
           (is_some (tboolean))
           (value
             (tstruct
               Either
               (is_left (tboolean))
               (left (tstruct ContractAddress (bytes (tbytes 32))))
               (right (tstruct UserAddress (bytes (tbytes 32))))))))))
    (constructor
      ()
      (seq (seq (const
                  (%tmp.6
                    (tstruct
                      Maybe
                      (is_some (tboolean))
                      (value
                        (tstruct
                          Either
                          (is_left (tboolean))
                          (left
                            (tstruct ContractAddress (bytes (tbytes 32))))
                          (right
                            (tstruct UserAddress (bytes (tbytes 32))))))))
                  (call %none.4))
                (public-ledger %last_caller.2 (0) write %tmp.6))
           (tuple))))
  (circuit
    %none.4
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
    (new (tstruct
           Maybe
           (is_some (tboolean))
           (value
             (tstruct
               Either
               (is_left (tboolean))
               (left (tstruct ContractAddress (bytes (tbytes 32))))
               (right (tstruct UserAddress (bytes (tbytes 32)))))))
         #f
         (default
           (tstruct
             Either
             (is_left (tboolean))
             (left (tstruct ContractAddress (bytes (tbytes 32))))
             (right (tstruct UserAddress (bytes (tbytes 32))))))))
  (circuit
    %capture.0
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
    (seq (const
           (%#{c n7fyg920ypxlqq9k0e2s61mcs-0}.5
             (tstruct
               Maybe
               (is_some (tboolean))
               (value
                 (tstruct
                   Either
                   (is_left (tboolean))
                   (left (tstruct ContractAddress (bytes (tbytes 32))))
                   (right (tstruct UserAddress (bytes (tbytes 32))))))))
           (public-ledger %kernel.3 () caller))
         (seq (public-ledger
                %last_caller.2
                (0)
                write
                %#{c n7fyg920ypxlqq9k0e2s61mcs-0}.5)
              %#{c n7fyg920ypxlqq9k0e2s61mcs-0}.5)))
  (circuit
    %get.1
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
    (public-ledger %last_caller.2 (0) read)))
