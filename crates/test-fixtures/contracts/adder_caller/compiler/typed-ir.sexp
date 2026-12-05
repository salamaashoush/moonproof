(program
  (type-descriptors (%descriptor.67 (tbytes 32))
    (%descriptor.68
      (tstruct ContractAddress (bytes (tbytes 32))))
    (%descriptor.69 (tfield (field-native)))
    (%descriptor.70 (tunsigned 18446744073709551615))
    (%descriptor.71 (tboolean))
    (%descriptor.72
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tbytes 32))))
    (%descriptor.73
      (tunsigned 340282366920938463463374607431768211455))
    (%descriptor.74 (tstruct UserAddress (bytes (tbytes 32))))
    (%descriptor.75
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ContractAddress (bytes (tbytes 32))))
        (right (tstruct UserAddress (bytes (tbytes 32))))))
    (%descriptor.76
      (tstruct
        Maybe
        (is_some (tboolean))
        (value
          (tstruct
            Either
            (is_left (tboolean))
            (left (tstruct ContractAddress (bytes (tbytes 32))))
            (right (tstruct UserAddress (bytes (tbytes 32))))))))
    (%descriptor.77 (tunsigned 255))
    (%descriptor.78 (tunsigned 4294967295)))
  (kernel-declaration (%kernel.6 () (Kernel)))
  (public-ledger-declaration
    ((%adder.3
       (0)
       (__compact_Cell
         (tcontract
           Adder
           (add #f
                ((tfield (field-native)))
                (tfield (field-native))))))
      (%last.4 (1) (__compact_Cell (tfield (field-native)))))
    (constructor
      ((%a.7
         (tcontract
           Adder
           (add #f
                ((tfield (field-native)))
                (tfield (field-native))))))
      (seq (call %setAdder.5 %a.7) (tuple))))
  (circuit
    %setAdder.5
    ((%a.8
       (tcontract
         Adder
         (add #f
              ((tfield (field-native)))
              (tfield (field-native))))))
    (ttuple)
    (seq (public-ledger %adder.3 (0) write %a.8) (tuple)))
  (circuit
    %add.0
    ((%value.9 (tfield (field-native))))
    (tfield (field-native))
    (seq (const
           (%#{sum cjz1u5ed1yu3u790d1rlbi38z-0}.10
             (tfield (field-native)))
           (contract-call
             add
             ((public-ledger %adder.3 (0) read)
               (tcontract
                 Adder
                 (add #f
                      ((tfield (field-native)))
                      (tfield (field-native)))))
             %value.9))
         (seq (public-ledger
                %last.4
                (1)
                write
                %#{sum cjz1u5ed1yu3u790d1rlbi38z-0}.10)
              %#{sum cjz1u5ed1yu3u790d1rlbi38z-0}.10)))
  (circuit
    %addTwice.1
    ((%value.11 (tfield (field-native))))
    (tfield (field-native))
    (seq (contract-call
           add
           ((public-ledger %adder.3 (0) read)
             (tcontract
               Adder
               (add #f ((tfield (field-native))) (tfield (field-native)))))
           %value.11)
         (seq (const
                (%#{sum cjz1u5ed1yu3u790d1rlbi38z-1}.12
                  (tfield (field-native)))
                (contract-call
                  add
                  ((public-ledger %adder.3 (0) read)
                    (tcontract
                      Adder
                      (add #f
                           ((tfield (field-native)))
                           (tfield (field-native)))))
                  %value.11))
              (seq (public-ledger
                     %last.4
                     (1)
                     write
                     %#{sum cjz1u5ed1yu3u790d1rlbi38z-1}.12)
                   %#{sum cjz1u5ed1yu3u790d1rlbi38z-1}.12))))
  (circuit
    %addVia.2
    ((%a.13
       (tcontract
         Adder
         (add #f ((tfield (field-native))) (tfield (field-native)))))
      (%value.14 (tfield (field-native))))
    (tfield (field-native))
    (seq (const
           (%#{sum cjz1u5ed1yu3u790d1rlbi38z-2}.15
             (tfield (field-native)))
           (contract-call
             add
             (%a.13
               (tcontract
                 Adder
                 (add #f
                      ((tfield (field-native)))
                      (tfield (field-native)))))
             %value.14))
         (seq (public-ledger
                %last.4
                (1)
                write
                %#{sum cjz1u5ed1yu3u790d1rlbi38z-2}.15)
              %#{sum cjz1u5ed1yu3u790d1rlbi38z-2}.15))))
