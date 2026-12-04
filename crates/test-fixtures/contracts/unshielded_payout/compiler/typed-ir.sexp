(program
  (type-descriptors (%descriptor.143 (tbytes 32))
    (%descriptor.144
      (tstruct ContractAddress (bytes (tbytes 32))))
    (%descriptor.145 (tunsigned 18446744073709551615))
    (%descriptor.146
      (tunsigned 340282366920938463463374607431768211455))
    (%descriptor.147 (tstruct UserAddress (bytes (tbytes 32))))
    (%descriptor.148 (tvector 2 (tbytes 32)))
    (%descriptor.149 (tboolean))
    (%descriptor.150
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tbytes 32))))
    (%descriptor.151
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ContractAddress (bytes (tbytes 32))))
        (right (tstruct UserAddress (bytes (tbytes 32))))))
    (%descriptor.152
      (tstruct
        Maybe
        (is_some (tboolean))
        (value
          (tstruct
            Either
            (is_left (tboolean))
            (left (tstruct ContractAddress (bytes (tbytes 32))))
            (right (tstruct UserAddress (bytes (tbytes 32))))))))
    (%descriptor.153 (tunsigned 255))
    (%descriptor.154 (tunsigned 4294967295)))
  (kernel-declaration (%kernel.3 () (Kernel)))
  (public-ledger-declaration () (constructor () (tuple)))
  (circuit
    %left.4
    ((%value.5 (tstruct ContractAddress (bytes (tbytes 32)))))
    (tstruct
      Either
      (is_left (tboolean))
      (left (tstruct ContractAddress (bytes (tbytes 32))))
      (right (tstruct UserAddress (bytes (tbytes 32)))))
    (new (tstruct
           Either
           (is_left (tboolean))
           (left (tstruct ContractAddress (bytes (tbytes 32))))
           (right (tstruct UserAddress (bytes (tbytes 32)))))
         #t
         %value.5
         (default (tstruct UserAddress (bytes (tbytes 32))))))
  (circuit
    %left.6
    ((%value.7 (tbytes 32)))
    (tstruct
      Either
      (is_left (tboolean))
      (left (tbytes 32))
      (right (tbytes 32)))
    (new (tstruct
           Either
           (is_left (tboolean))
           (left (tbytes 32))
           (right (tbytes 32)))
         #t
         %value.7
         (default (tbytes 32))))
  (circuit
    %right.8
    ((%value.9 (tstruct UserAddress (bytes (tbytes 32)))))
    (tstruct
      Either
      (is_left (tboolean))
      (left (tstruct ContractAddress (bytes (tbytes 32))))
      (right (tstruct UserAddress (bytes (tbytes 32)))))
    (new (tstruct
           Either
           (is_left (tboolean))
           (left (tstruct ContractAddress (bytes (tbytes 32))))
           (right (tstruct UserAddress (bytes (tbytes 32)))))
         #f
         (default (tstruct ContractAddress (bytes (tbytes 32))))
         %value.9))
  (circuit
    %tokenType.10
    ((%domain_sep.11 (tbytes 32))
      (%contractAddress.12
        (tstruct ContractAddress (bytes (tbytes 32)))))
    (tbytes 32)
    (call
      %persistentCommit.13
      (tuple %domain_sep.11 (elt-ref %contractAddress.12 bytes 0))
      #vu8(109 105 100 110 105 103 104 116 58 100 101 114 105 118
           101 95 116 111 107 101 110 0 0 0 0 0 0 0 0 0 0 0)))
  (circuit
    %mintUnshieldedToken.14
    ((%domainSep.15 (tbytes 32))
      (%amount.16 (tunsigned 18446744073709551615))
      (%recipient.17
        (tstruct
          Either
          (is_left (tboolean))
          (left (tstruct ContractAddress (bytes (tbytes 32))))
          (right (tstruct UserAddress (bytes (tbytes 32)))))))
    (tbytes 32)
    (seq (public-ledger %kernel.3 () mintUnshielded
           %domainSep.15 %amount.16)
         (seq (const
                (%#{color bhz0s7ugnexpi32o3avr18cq4-56754}.18 (tbytes 32))
                (call
                  %tokenType.10
                  %domainSep.15
                  (public-ledger %kernel.3 () self)))
              (seq (seq (const
                          (%tmp.33
                            (tstruct
                              Either
                              (is_left (tboolean))
                              (left (tbytes 32))
                              (right (tbytes 32))))
                          (call
                            %left.6
                            %#{color bhz0s7ugnexpi32o3avr18cq4-56754}.18))
                        (seq (const
                               (%tmp.34
                                 (tunsigned
                                   340282366920938463463374607431768211455))
                               (safe-cast
                                 (tunsigned
                                   340282366920938463463374607431768211455)
                                 (tunsigned 18446744073709551615)
                                 %amount.16))
                             (public-ledger %kernel.3 ()
                               claimUnshieldedCoinSpend %tmp.33
                               %recipient.17 %tmp.34)))
                   (if (and (elt-ref %recipient.17 is_left 0)
                            (== (elt-ref
                                  (elt-ref %recipient.17 left 1)
                                  bytes
                                  0)
                                (elt-ref
                                  (public-ledger %kernel.3 () self)
                                  bytes
                                  0)))
                       (seq (const
                              (%tmp.35
                                (tstruct
                                  Either
                                  (is_left (tboolean))
                                  (left (tbytes 32))
                                  (right (tbytes 32))))
                              (call
                                %left.6
                                %#{color bhz0s7ugnexpi32o3avr18cq4-56754}.18))
                            (seq (const
                                   (%tmp.36
                                     (tunsigned
                                       340282366920938463463374607431768211455))
                                   (safe-cast
                                     (tunsigned
                                       340282366920938463463374607431768211455)
                                     (tunsigned 18446744073709551615)
                                     %amount.16))
                                 (public-ledger %kernel.3 ()
                                   incUnshieldedInputs %tmp.35 %tmp.36))))
                   %#{color bhz0s7ugnexpi32o3avr18cq4-56754}.18))))
  (circuit
    %sendUnshielded.19
    ((%color.20 (tbytes 32))
      (%amount.21
        (tunsigned 340282366920938463463374607431768211455))
      (%recipient.22
        (tstruct
          Either
          (is_left (tboolean))
          (left (tstruct ContractAddress (bytes (tbytes 32))))
          (right (tstruct UserAddress (bytes (tbytes 32)))))))
    (ttuple)
    (seq (seq (const
                (%tmp.37
                  (tstruct
                    Either
                    (is_left (tboolean))
                    (left (tbytes 32))
                    (right (tbytes 32))))
                (call %left.6 %color.20))
              (public-ledger %kernel.3 () incUnshieldedOutputs %tmp.37
                %amount.21))
         (seq (const
                (%tmp.38
                  (tstruct
                    Either
                    (is_left (tboolean))
                    (left (tbytes 32))
                    (right (tbytes 32))))
                (call %left.6 %color.20))
              (public-ledger %kernel.3 () claimUnshieldedCoinSpend %tmp.38
                %recipient.22 %amount.21))
         (if (and (elt-ref %recipient.22 is_left 0)
                  (== (elt-ref (elt-ref %recipient.22 left 1) bytes 0)
                      (elt-ref (public-ledger %kernel.3 () self) bytes 0)))
             (seq (const
                    (%tmp.39
                      (tstruct
                        Either
                        (is_left (tboolean))
                        (left (tbytes 32))
                        (right (tbytes 32))))
                    (call %left.6 %color.20))
                  (public-ledger %kernel.3 () incUnshieldedInputs %tmp.39
                    %amount.21)))
         (tuple)))
  (native
    %persistentCommit.13
    ((%value.23 (tvector 2 (tbytes 32))) (%rand.24 (tbytes 32)))
    (tbytes 32))
  (circuit
    %payout.1
    ((%domainSep.25 (tbytes 32))
      (%amount.26 (tunsigned 18446744073709551615))
      (%recipient.27 (tstruct UserAddress (bytes (tbytes 32)))))
    (tbytes 32)
    (call
      %mintUnshieldedToken.14
      %domainSep.25
      %amount.26
      (call %right.8 %recipient.27)))
  (circuit
    %deposit.0
    ((%domainSep.28 (tbytes 32))
      (%amount.29 (tunsigned 18446744073709551615)))
    (tbytes 32)
    (call
      %mintUnshieldedToken.14
      %domainSep.28
      %amount.29
      (call %left.4 (public-ledger %kernel.3 () self))))
  (circuit
    %withdraw.2
    ((%color.30 (tbytes 32))
      (%amount.31
        (tunsigned 340282366920938463463374607431768211455))
      (%recipient.32 (tstruct UserAddress (bytes (tbytes 32)))))
    (ttuple)
    (seq (call
           %sendUnshielded.19
           %color.30
           %amount.31
           (call %right.8 %recipient.32))
         (tuple))))
