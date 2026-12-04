(program
  (type-descriptors (%descriptor.11 (tfield (field-native)))
    (%descriptor.12 (tunsigned 18446744073709551615))
    (%descriptor.13 (tboolean)) (%descriptor.14 (tbytes 32))
    (%descriptor.15
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tbytes 32))))
    (%descriptor.16
      (tunsigned 340282366920938463463374607431768211455))
    (%descriptor.17
      (tstruct ContractAddress (bytes (tbytes 32))))
    (%descriptor.18 (tstruct UserAddress (bytes (tbytes 32))))
    (%descriptor.19
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ContractAddress (bytes (tbytes 32))))
        (right (tstruct UserAddress (bytes (tbytes 32))))))
    (%descriptor.20
      (tstruct
        Maybe
        (is_some (tboolean))
        (value
          (tstruct
            Either
            (is_left (tboolean))
            (left (tstruct ContractAddress (bytes (tbytes 32))))
            (right (tstruct UserAddress (bytes (tbytes 32))))))))
    (%descriptor.21 (tunsigned 255))
    (%descriptor.22 (tunsigned 4294967295)))
  (kernel-declaration (%kernel.2 () (Kernel)))
  (public-ledger-declaration
    ((%total.1 (0) (__compact_Cell (tfield (field-native)))))
    (constructor () (tuple)))
  (circuit
    %add.0
    ((%value.3 (tfield (field-native))))
    (tfield (field-native))
    (seq (seq (const
                (%tmp.4 (tfield (field-native)))
                (+ (tfield (field-native))
                   (public-ledger %total.1 (0) read)
                   %value.3))
              (public-ledger %total.1 (0) write %tmp.4))
         (public-ledger %total.1 (0) read))))
