(program
  (type-descriptors (%descriptor.74 (tbytes 32))
    (%descriptor.75
      (tunsigned 340282366920938463463374607431768211455))
    (%descriptor.76
      (tstruct
        ShieldedCoinInfo
        (nonce (tbytes 32))
        (color (tbytes 32))
        (value
          (tunsigned 340282366920938463463374607431768211455))))
    (%descriptor.77 (tbytes 21)) (%descriptor.78 (tboolean))
    (%descriptor.79
      (tstruct CoinPreimage (domain_sep (tbytes 21))
        (info
          (tstruct
            ShieldedCoinInfo
            (nonce (tbytes 32))
            (color (tbytes 32))
            (value
              (tunsigned 340282366920938463463374607431768211455))))
        (dataType (tboolean)) (data (tbytes 32))))
    (%descriptor.80
      (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
    (%descriptor.81
      (tstruct ContractAddress (bytes (tbytes 32))))
    (%descriptor.82
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
        (right (tstruct ContractAddress (bytes (tbytes 32))))))
    (%descriptor.83
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tbytes 32))))
    (%descriptor.84 (tunsigned 18446744073709551615))
    (%descriptor.85 (tstruct UserAddress (bytes (tbytes 32))))
    (%descriptor.86
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ContractAddress (bytes (tbytes 32))))
        (right (tstruct UserAddress (bytes (tbytes 32))))))
    (%descriptor.87
      (tstruct
        Maybe
        (is_some (tboolean))
        (value
          (tstruct
            Either
            (is_left (tboolean))
            (left (tstruct ContractAddress (bytes (tbytes 32))))
            (right (tstruct UserAddress (bytes (tbytes 32))))))))
    (%descriptor.88 (tunsigned 255))
    (%descriptor.89 (tunsigned 4294967295)))
  (kernel-declaration (%kernel.1 () (Kernel)))
  (public-ledger-declaration () (constructor () (tuple)))
  (circuit
    %left.2
    ((%value.3 (tbytes 32)))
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
         %value.3
         (default (tbytes 32))))
  (circuit
    %right.4
    ((%value.5 (tstruct ContractAddress (bytes (tbytes 32)))))
    (tstruct
      Either
      (is_left (tboolean))
      (left (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
      (right (tstruct ContractAddress (bytes (tbytes 32)))))
    (new (tstruct
           Either
           (is_left (tboolean))
           (left (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
           (right (tstruct ContractAddress (bytes (tbytes 32)))))
         #f
         (default (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
         %value.5))
  (circuit
    %nativeToken.6
    ()
    (tbytes 32)
    #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
         0 0 0 0))
  (circuit
    %receiveShielded.7
    ((%coin.8
       (tstruct
         ShieldedCoinInfo
         (nonce (tbytes 32))
         (color (tbytes 32))
         (value
           (tunsigned 340282366920938463463374607431768211455)))))
    (ttuple)
    (seq (seq (const
                (%#{recipient bhz0s7ugnexpi32o3avr18cq4-56745}.9
                  (tstruct
                    Either
                    (is_left (tboolean))
                    (left (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
                    (right (tstruct ContractAddress (bytes (tbytes 32))))))
                (call %right.4 (public-ledger %kernel.1 () self)))
              (seq (call
                     %createZswapOutput.10
                     %coin.8
                     %#{recipient bhz0s7ugnexpi32o3avr18cq4-56745}.9)
                   (seq (const
                          (%tmp.23 (tbytes 32))
                          (call
                            %coinCommitment.11
                            %coin.8
                            %#{recipient bhz0s7ugnexpi32o3avr18cq4-56745}.9))
                        (public-ledger
                          %kernel.1
                          ()
                          claimZswapCoinReceive
                          %tmp.23))))
         (tuple)))
  (circuit
    %coinCommitment.11
    ((%coin.12
       (tstruct
         ShieldedCoinInfo
         (nonce (tbytes 32))
         (color (tbytes 32))
         (value
           (tunsigned 340282366920938463463374607431768211455))))
      (%recipient.13
        (tstruct
          Either
          (is_left (tboolean))
          (left (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
          (right (tstruct ContractAddress (bytes (tbytes 32)))))))
    (tbytes 32)
    (call
      %persistentHash.14
      (new (tstruct CoinPreimage (domain_sep (tbytes 21))
             (info
               (tstruct
                 ShieldedCoinInfo
                 (nonce (tbytes 32))
                 (color (tbytes 32))
                 (value
                   (tunsigned 340282366920938463463374607431768211455))))
             (dataType (tboolean)) (data (tbytes 32)))
           #vu8(109 105 100 110 105 103 104 116 58 122 115 119 97 112
                45 99 99 91 118 49 93)
           %coin.12 (elt-ref %recipient.13 is_left 0)
           (if (elt-ref %recipient.13 is_left 0)
               (elt-ref (elt-ref %recipient.13 left 1) bytes 0)
               (elt-ref (elt-ref %recipient.13 right 2) bytes 0)))))
  (circuit
    %receiveUnshielded.15
    ((%color.16 (tbytes 32))
      (%amount.17
        (tunsigned 340282366920938463463374607431768211455)))
    (ttuple)
    (seq (seq (const
                (%tmp.24
                  (tstruct
                    Either
                    (is_left (tboolean))
                    (left (tbytes 32))
                    (right (tbytes 32))))
                (call %left.2 %color.16))
              (public-ledger %kernel.1 () incUnshieldedInputs %tmp.24
                %amount.17))
         (tuple)))
  (native
    %persistentHash.14
    ((%value.18
       (tstruct CoinPreimage (domain_sep (tbytes 21))
         (info
           (tstruct
             ShieldedCoinInfo
             (nonce (tbytes 32))
             (color (tbytes 32))
             (value
               (tunsigned 340282366920938463463374607431768211455))))
         (dataType (tboolean)) (data (tbytes 32)))))
    (tbytes 32))
  (native
    %createZswapOutput.10
    ((%coin.19
       (tstruct
         ShieldedCoinInfo
         (nonce (tbytes 32))
         (color (tbytes 32))
         (value
           (tunsigned 340282366920938463463374607431768211455))))
      (%recipient.20
        (tstruct
          Either
          (is_left (tboolean))
          (left (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
          (right (tstruct ContractAddress (bytes (tbytes 32)))))))
    (ttuple))
  (circuit
    %deposit.0
    ((%coin.21
       (tstruct
         ShieldedCoinInfo
         (nonce (tbytes 32))
         (color (tbytes 32))
         (value
           (tunsigned 340282366920938463463374607431768211455))))
      (%night.22
        (tunsigned 340282366920938463463374607431768211455)))
    (ttuple)
    (seq (call %receiveShielded.7 %coin.21)
         (call %receiveUnshielded.15 (call %nativeToken.6) %night.22)
         (tuple))))
