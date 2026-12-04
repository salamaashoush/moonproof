(program
  (type-descriptors (%descriptor.90 (tbytes 32))
    (%descriptor.91
      (tunsigned 340282366920938463463374607431768211455))
    (%descriptor.92
      (tstruct
        ShieldedCoinInfo
        (nonce (tbytes 32))
        (color (tbytes 32))
        (value
          (tunsigned 340282366920938463463374607431768211455))))
    (%descriptor.93 (tboolean))
    (%descriptor.94
      (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
    (%descriptor.95
      (tstruct ContractAddress (bytes (tbytes 32))))
    (%descriptor.96
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
        (right (tstruct ContractAddress (bytes (tbytes 32))))))
    (%descriptor.97 (tunsigned 18446744073709551615))
    (%descriptor.98 (tbytes 21))
    (%descriptor.99
      (tstruct CoinPreimage (domain_sep (tbytes 21))
        (info
          (tstruct
            ShieldedCoinInfo
            (nonce (tbytes 32))
            (color (tbytes 32))
            (value
              (tunsigned 340282366920938463463374607431768211455))))
        (dataType (tboolean)) (data (tbytes 32))))
    (%descriptor.100 (tvector 2 (tbytes 32)))
    (%descriptor.101
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tbytes 32))))
    (%descriptor.102 (tstruct UserAddress (bytes (tbytes 32))))
    (%descriptor.103
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ContractAddress (bytes (tbytes 32))))
        (right (tstruct UserAddress (bytes (tbytes 32))))))
    (%descriptor.104
      (tstruct
        Maybe
        (is_some (tboolean))
        (value
          (tstruct
            Either
            (is_left (tboolean))
            (left (tstruct ContractAddress (bytes (tbytes 32))))
            (right (tstruct UserAddress (bytes (tbytes 32))))))))
    (%descriptor.105 (tunsigned 255))
    (%descriptor.106 (tunsigned 4294967295)))
  (kernel-declaration (%kernel.1 () (Kernel)))
  (public-ledger-declaration () (constructor () (tuple)))
  (circuit
    %left.2
    ((%value.3
       (tstruct ZswapCoinPublicKey (bytes (tbytes 32)))))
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
         #t
         %value.3
         (default (tstruct ContractAddress (bytes (tbytes 32))))))
  (circuit
    %tokenType.4
    ((%domain_sep.5 (tbytes 32))
      (%contractAddress.6
        (tstruct ContractAddress (bytes (tbytes 32)))))
    (tbytes 32)
    (call
      %persistentCommit.7
      (tuple %domain_sep.5 (elt-ref %contractAddress.6 bytes 0))
      #vu8(109 105 100 110 105 103 104 116 58 100 101 114 105 118
           101 95 116 111 107 101 110 0 0 0 0 0 0 0 0 0 0 0)))
  (circuit
    %mintShieldedToken.8
    ((%domain_sep.9 (tbytes 32))
      (%value.10 (tunsigned 18446744073709551615))
      (%nonce.11 (tbytes 32))
      (%recipient.12
        (tstruct
          Either
          (is_left (tboolean))
          (left (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
          (right (tstruct ContractAddress (bytes (tbytes 32)))))))
    (tstruct
      ShieldedCoinInfo
      (nonce (tbytes 32))
      (color (tbytes 32))
      (value (tunsigned 340282366920938463463374607431768211455)))
    (seq (const
           (%#{coin bhz0s7ugnexpi32o3avr18cq4-56744}.13
             (tstruct
               ShieldedCoinInfo
               (nonce (tbytes 32))
               (color (tbytes 32))
               (value
                 (tunsigned 340282366920938463463374607431768211455))))
           (new (tstruct
                  ShieldedCoinInfo
                  (nonce (tbytes 32))
                  (color (tbytes 32))
                  (value
                    (tunsigned 340282366920938463463374607431768211455)))
                %nonce.11
                (call
                  %tokenType.4
                  %domain_sep.9
                  (public-ledger %kernel.1 () self))
                (safe-cast
                  (tunsigned 340282366920938463463374607431768211455)
                  (tunsigned 18446744073709551615)
                  %value.10)))
         (seq (public-ledger %kernel.1 () mintShielded %domain_sep.9
                %value.10)
              (call
                %createZswapOutput.14
                %#{coin bhz0s7ugnexpi32o3avr18cq4-56744}.13
                %recipient.12)
              (seq (const
                     (%#{cm bhz0s7ugnexpi32o3avr18cq4-56743}.15
                       (tbytes 32))
                     (call
                       %coinCommitment.16
                       %#{coin bhz0s7ugnexpi32o3avr18cq4-56744}.13
                       %recipient.12))
                   (seq (public-ledger
                          %kernel.1
                          ()
                          claimZswapCoinSpend
                          %#{cm bhz0s7ugnexpi32o3avr18cq4-56743}.15)
                        (if (and (not (elt-ref %recipient.12 is_left 0))
                                 (== (elt-ref
                                       (elt-ref %recipient.12 right 2)
                                       bytes
                                       0)
                                     (elt-ref
                                       (public-ledger %kernel.1 () self)
                                       bytes
                                       0)))
                            (public-ledger
                              %kernel.1
                              ()
                              claimZswapCoinReceive
                              %#{cm bhz0s7ugnexpi32o3avr18cq4-56743}.15))
                        %#{coin bhz0s7ugnexpi32o3avr18cq4-56744}.13)))))
  (circuit
    %coinCommitment.16
    ((%coin.17
       (tstruct
         ShieldedCoinInfo
         (nonce (tbytes 32))
         (color (tbytes 32))
         (value
           (tunsigned 340282366920938463463374607431768211455))))
      (%recipient.18
        (tstruct
          Either
          (is_left (tboolean))
          (left (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
          (right (tstruct ContractAddress (bytes (tbytes 32)))))))
    (tbytes 32)
    (call
      %persistentHash.19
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
           %coin.17 (elt-ref %recipient.18 is_left 0)
           (if (elt-ref %recipient.18 is_left 0)
               (elt-ref (elt-ref %recipient.18 left 1) bytes 0)
               (elt-ref (elt-ref %recipient.18 right 2) bytes 0)))))
  (native
    %persistentHash.19
    ((%value.20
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
    %persistentCommit.7
    ((%value.21 (tvector 2 (tbytes 32))) (%rand.22 (tbytes 32)))
    (tbytes 32))
  (native
    %createZswapOutput.14
    ((%coin.23
       (tstruct
         ShieldedCoinInfo
         (nonce (tbytes 32))
         (color (tbytes 32))
         (value
           (tunsigned 340282366920938463463374607431768211455))))
      (%recipient.24
        (tstruct
          Either
          (is_left (tboolean))
          (left (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
          (right (tstruct ContractAddress (bytes (tbytes 32)))))))
    (ttuple))
  (circuit
    %mint.0
    ((%domainSep.25 (tbytes 32))
      (%value.26 (tunsigned 18446744073709551615))
      (%nonce.27 (tbytes 32))
      (%recipient.28
        (tstruct ZswapCoinPublicKey (bytes (tbytes 32)))))
    (ttuple)
    (seq (call %mintShieldedToken.8 %domainSep.25 %value.26
           %nonce.27 (call %left.2 %recipient.28))
         (tuple))))
