(program
 (type-descriptors (%descriptor.226 (tbytes 32))
  (%descriptor.227
    (tunsigned 340282366920938463463374607431768211455))
  (%descriptor.228 (tunsigned 18446744073709551615))
  (%descriptor.229
    (tstruct QualifiedShieldedCoinInfo (nonce (tbytes 32))
      (color (tbytes 32))
      (value (tunsigned 340282366920938463463374607431768211455))
      (mt_index (tunsigned 18446744073709551615))))
  (%descriptor.230
    (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
  (%descriptor.231 (tboolean))
  (%descriptor.232
    (tstruct
      ShieldedCoinInfo
      (nonce (tbytes 32))
      (color (tbytes 32))
      (value
        (tunsigned 340282366920938463463374607431768211455))))
  (%descriptor.233
    (tstruct
      Maybe
      (is_some (tboolean))
      (value
        (tstruct
          ShieldedCoinInfo
          (nonce (tbytes 32))
          (color (tbytes 32))
          (value
            (tunsigned 340282366920938463463374607431768211455))))))
  (%descriptor.234
    (tstruct
      ShieldedSendResult
      (change
        (tstruct
          Maybe
          (is_some (tboolean))
          (value
            (tstruct
              ShieldedCoinInfo
              (nonce (tbytes 32))
              (color (tbytes 32))
              (value
                (tunsigned 340282366920938463463374607431768211455))))))
      (sent
        (tstruct
          ShieldedCoinInfo
          (nonce (tbytes 32))
          (color (tbytes 32))
          (value
            (tunsigned 340282366920938463463374607431768211455))))))
  (%descriptor.235
    (tstruct ContractAddress (bytes (tbytes 32))))
  (%descriptor.236
    (tstruct
      Either
      (is_left (tboolean))
      (left (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
      (right (tstruct ContractAddress (bytes (tbytes 32))))))
  (%descriptor.237 (tfield (field-native)))
  (%descriptor.238 (tbytes 21))
  (%descriptor.239
    (tstruct CoinPreimage (domain_sep (tbytes 21))
      (info
        (tstruct
          ShieldedCoinInfo
          (nonce (tbytes 32))
          (color (tbytes 32))
          (value
            (tunsigned 340282366920938463463374607431768211455))))
      (dataType (tboolean)) (data (tbytes 32))))
  (%descriptor.240 (tvector 2 (tfield (field-native))))
  (%descriptor.241
    (tstruct
      Either
      (is_left (tboolean))
      (left (tbytes 32))
      (right (tbytes 32))))
  (%descriptor.242 (tstruct UserAddress (bytes (tbytes 32))))
  (%descriptor.243
    (tstruct
      Either
      (is_left (tboolean))
      (left (tstruct ContractAddress (bytes (tbytes 32))))
      (right (tstruct UserAddress (bytes (tbytes 32))))))
  (%descriptor.244
    (tstruct
      Maybe
      (is_some (tboolean))
      (value
        (tstruct
          Either
          (is_left (tboolean))
          (left (tstruct ContractAddress (bytes (tbytes 32))))
          (right (tstruct UserAddress (bytes (tbytes 32))))))))
  (%descriptor.245 (tunsigned 255))
  (%descriptor.246 (tunsigned 4294967295)))
 (kernel-declaration (%kernel.2 () (Kernel)))
 (public-ledger-declaration () (constructor () (tuple)))
 (circuit
   %some.3
   ((%value.4
      (tstruct
        ShieldedCoinInfo
        (nonce (tbytes 32))
        (color (tbytes 32))
        (value
          (tunsigned 340282366920938463463374607431768211455)))))
   (tstruct
     Maybe
     (is_some (tboolean))
     (value
       (tstruct
         ShieldedCoinInfo
         (nonce (tbytes 32))
         (color (tbytes 32))
         (value
           (tunsigned 340282366920938463463374607431768211455)))))
   (new (tstruct
          Maybe
          (is_some (tboolean))
          (value
            (tstruct
              ShieldedCoinInfo
              (nonce (tbytes 32))
              (color (tbytes 32))
              (value
                (tunsigned 340282366920938463463374607431768211455)))))
        #t
        %value.4))
 (circuit
   %none.5
   ()
   (tstruct
     Maybe
     (is_some (tboolean))
     (value
       (tstruct
         ShieldedCoinInfo
         (nonce (tbytes 32))
         (color (tbytes 32))
         (value
           (tunsigned 340282366920938463463374607431768211455)))))
   (new (tstruct
          Maybe
          (is_some (tboolean))
          (value
            (tstruct
              ShieldedCoinInfo
              (nonce (tbytes 32))
              (color (tbytes 32))
              (value
                (tunsigned 340282366920938463463374607431768211455)))))
        #f
        (default
          (tstruct
            ShieldedCoinInfo
            (nonce (tbytes 32))
            (color (tbytes 32))
            (value
              (tunsigned 340282366920938463463374607431768211455))))))
 (circuit
   %left.6
   ((%value.7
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
        %value.7
        (default (tstruct ContractAddress (bytes (tbytes 32))))))
 (circuit
   %right.8
   ((%value.9 (tstruct ContractAddress (bytes (tbytes 32)))))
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
        %value.9))
 (circuit
   %receiveShielded.10
   ((%coin.11
      (tstruct
        ShieldedCoinInfo
        (nonce (tbytes 32))
        (color (tbytes 32))
        (value
          (tunsigned 340282366920938463463374607431768211455)))))
   (ttuple)
   (seq (seq (const
               (%#{recipient bhz0s7ugnexpi32o3avr18cq4-56745}.12
                 (tstruct
                   Either
                   (is_left (tboolean))
                   (left (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
                   (right (tstruct ContractAddress (bytes (tbytes 32))))))
               (call %right.8 (public-ledger %kernel.2 () self)))
             (seq (call
                    %createZswapOutput.13
                    %coin.11
                    %#{recipient bhz0s7ugnexpi32o3avr18cq4-56745}.12)
                  (seq (const
                         (%tmp.48 (tbytes 32))
                         (call
                           %coinCommitment.14
                           %coin.11
                           %#{recipient bhz0s7ugnexpi32o3avr18cq4-56745}.12))
                       (public-ledger
                         %kernel.2
                         ()
                         claimZswapCoinReceive
                         %tmp.48))))
        (tuple)))
 (circuit
   %sendShielded.15
   ((%input.16
      (tstruct QualifiedShieldedCoinInfo (nonce (tbytes 32))
        (color (tbytes 32))
        (value (tunsigned 340282366920938463463374607431768211455))
        (mt_index (tunsigned 18446744073709551615))))
     (%recipient.17
       (tstruct
         Either
         (is_left (tboolean))
         (left (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
         (right (tstruct ContractAddress (bytes (tbytes 32))))))
     (%value.18
       (tunsigned 340282366920938463463374607431768211455)))
   (tstruct
     ShieldedSendResult
     (change
       (tstruct
         Maybe
         (is_some (tboolean))
         (value
           (tstruct
             ShieldedCoinInfo
             (nonce (tbytes 32))
             (color (tbytes 32))
             (value
               (tunsigned 340282366920938463463374607431768211455))))))
     (sent
       (tstruct
         ShieldedCoinInfo
         (nonce (tbytes 32))
         (color (tbytes 32))
         (value
           (tunsigned 340282366920938463463374607431768211455)))))
   (seq (const
          (%#{selfAddr bhz0s7ugnexpi32o3avr18cq4-56748}.19
            (tstruct ContractAddress (bytes (tbytes 32))))
          (public-ledger %kernel.2 () self))
        (seq (call %createZswapInput.20 %input.16)
             (seq (const
                    (%tmp.49 (tbytes 32))
                    (call
                      %coinNullifier.21
                      (call %downcastQualifiedCoin.22 %input.16)
                      %#{selfAddr bhz0s7ugnexpi32o3avr18cq4-56748}.19))
                  (public-ledger %kernel.2 () claimZswapNullifier %tmp.49))
             (seq (seq (const
                         ((%t.47
                            (tunsigned
                              340282366920938463463374607431768211455))))
                       (const
                         (%#{change bhz0s7ugnexpi32o3avr18cq4-56746}.23
                           (tunsigned
                             340282366920938463463374607431768211455))
                         (seq (= %t.47 (elt-ref %input.16 value 2))
                              (seq (assert
                                     (>= %t.47 %value.18)
                                     "result of subtraction would be negative")
                                   (- (tunsigned
                                        340282366920938463463374607431768211455)
                                      %t.47
                                      %value.18)))))
                  (seq (const
                         (%#{output bhz0s7ugnexpi32o3avr18cq4-56747}.24
                           (tstruct
                             ShieldedCoinInfo
                             (nonce (tbytes 32))
                             (color (tbytes 32))
                             (value
                               (tunsigned
                                 340282366920938463463374607431768211455))))
                         (new (tstruct
                                ShieldedCoinInfo
                                (nonce (tbytes 32))
                                (color (tbytes 32))
                                (value
                                  (tunsigned
                                    340282366920938463463374607431768211455)))
                              (call
                                %upgradeFromTransient.25
                                (call
                                  %transientHash.26
                                  (tuple
                                    (cast-from-bytes
                                      (tfield (field-native))
                                      28
                                      #vu8(109 105 100 110 105 103 104 116
                                           58 107 101 114 110 101 108 58
                                           110 111 110 99 101 95 101 118
                                           111 108 118 101))
                                    (call
                                      %degradeToTransient.27
                                      (elt-ref %input.16 nonce 0)))))
                              (elt-ref %input.16 color 1)
                              %value.18))
                       (seq (call
                              %createZswapOutput.13
                              %#{output bhz0s7ugnexpi32o3avr18cq4-56747}.24
                              %recipient.17)
                            (seq (const
                                   (%tmp.50 (tbytes 32))
                                   (call
                                     %coinCommitment.14
                                     %#{output bhz0s7ugnexpi32o3avr18cq4-56747}.24
                                     %recipient.17))
                                 (public-ledger
                                   %kernel.2
                                   ()
                                   claimZswapCoinSpend
                                   %tmp.50))
                            (if (and (not (elt-ref
                                            %recipient.17
                                            is_left
                                            0))
                                     (== (elt-ref
                                           (elt-ref %recipient.17 right 2)
                                           bytes
                                           0)
                                         (elt-ref
                                           %#{selfAddr bhz0s7ugnexpi32o3avr18cq4-56748}.19
                                           bytes
                                           0)))
                                (seq (const
                                       (%tmp.51 (tbytes 32))
                                       (call
                                         %coinCommitment.14
                                         %#{output bhz0s7ugnexpi32o3avr18cq4-56747}.24
                                         %recipient.17))
                                     (public-ledger
                                       %kernel.2
                                       ()
                                       claimZswapCoinReceive
                                       %tmp.51)))
                            (if (== %#{change bhz0s7ugnexpi32o3avr18cq4-56746}.23
                                    (safe-cast
                                      (tunsigned
                                        340282366920938463463374607431768211455)
                                      (tunsigned 0)
                                      0))
                                (new (tstruct
                                       ShieldedSendResult
                                       (change
                                         (tstruct
                                           Maybe
                                           (is_some (tboolean))
                                           (value
                                             (tstruct
                                               ShieldedCoinInfo
                                               (nonce (tbytes 32))
                                               (color (tbytes 32))
                                               (value
                                                 (tunsigned
                                                   340282366920938463463374607431768211455))))))
                                       (sent
                                         (tstruct
                                           ShieldedCoinInfo
                                           (nonce (tbytes 32))
                                           (color (tbytes 32))
                                           (value
                                             (tunsigned
                                               340282366920938463463374607431768211455)))))
                                     (call %none.5)
                                     %#{output bhz0s7ugnexpi32o3avr18cq4-56747}.24)
                                (seq (const
                                       (%#{changeCoin bhz0s7ugnexpi32o3avr18cq4-56749}.28
                                         (tstruct
                                           ShieldedCoinInfo
                                           (nonce (tbytes 32))
                                           (color (tbytes 32))
                                           (value
                                             (tunsigned
                                               340282366920938463463374607431768211455))))
                                       (new (tstruct
                                              ShieldedCoinInfo
                                              (nonce (tbytes 32))
                                              (color (tbytes 32))
                                              (value
                                                (tunsigned
                                                  340282366920938463463374607431768211455)))
                                            (call
                                              %upgradeFromTransient.25
                                              (call
                                                %transientHash.26
                                                (tuple
                                                  (cast-from-bytes
                                                    (tfield (field-native))
                                                    30
                                                    #vu8(109 105 100 110
                                                         105 103 104 116 58
                                                         107 101 114 110
                                                         101 108 58 110 111
                                                         110 99 101 95 101
                                                         118 111 108 118
                                                         101 47 50))
                                                  (call
                                                    %degradeToTransient.27
                                                    (elt-ref
                                                      %input.16
                                                      nonce
                                                      0)))))
                                            (elt-ref %input.16 color 1)
                                            %#{change bhz0s7ugnexpi32o3avr18cq4-56746}.23))
                                     (seq (call
                                            %createZswapOutput.13
                                            %#{changeCoin bhz0s7ugnexpi32o3avr18cq4-56749}.28
                                            (call
                                              %right.8
                                              %#{selfAddr bhz0s7ugnexpi32o3avr18cq4-56748}.19))
                                          (seq (const
                                                 (%#{cm bhz0s7ugnexpi32o3avr18cq4-56750}.29
                                                   (tbytes 32))
                                                 (call
                                                   %coinCommitment.14
                                                   %#{changeCoin bhz0s7ugnexpi32o3avr18cq4-56749}.28
                                                   (call
                                                     %right.8
                                                     %#{selfAddr bhz0s7ugnexpi32o3avr18cq4-56748}.19)))
                                               (seq (public-ledger
                                                      %kernel.2
                                                      ()
                                                      claimZswapCoinSpend
                                                      %#{cm bhz0s7ugnexpi32o3avr18cq4-56750}.29)
                                                    (public-ledger
                                                      %kernel.2
                                                      ()
                                                      claimZswapCoinReceive
                                                      %#{cm bhz0s7ugnexpi32o3avr18cq4-56750}.29)
                                                    (new (tstruct
                                                           ShieldedSendResult
                                                           (change
                                                             (tstruct
                                                               Maybe
                                                               (is_some
                                                                 (tboolean))
                                                               (value
                                                                 (tstruct
                                                                   ShieldedCoinInfo
                                                                   (nonce
                                                                     (tbytes
                                                                       32))
                                                                   (color
                                                                     (tbytes
                                                                       32))
                                                                   (value
                                                                     (tunsigned
                                                                       340282366920938463463374607431768211455))))))
                                                           (sent
                                                             (tstruct
                                                               ShieldedCoinInfo
                                                               (nonce
                                                                 (tbytes
                                                                   32))
                                                               (color
                                                                 (tbytes
                                                                   32))
                                                               (value
                                                                 (tunsigned
                                                                   340282366920938463463374607431768211455)))))
                                                         (call
                                                           %some.3
                                                           %#{changeCoin bhz0s7ugnexpi32o3avr18cq4-56749}.28)
                                                         %#{output bhz0s7ugnexpi32o3avr18cq4-56747}.24))))))))))))
 (circuit
   %downcastQualifiedCoin.22
   ((%coin.30
      (tstruct QualifiedShieldedCoinInfo (nonce (tbytes 32))
        (color (tbytes 32))
        (value (tunsigned 340282366920938463463374607431768211455))
        (mt_index (tunsigned 18446744073709551615)))))
   (tstruct
     ShieldedCoinInfo
     (nonce (tbytes 32))
     (color (tbytes 32))
     (value (tunsigned 340282366920938463463374607431768211455)))
   (new (tstruct
          ShieldedCoinInfo
          (nonce (tbytes 32))
          (color (tbytes 32))
          (value (tunsigned 340282366920938463463374607431768211455)))
        (elt-ref %coin.30 nonce 0)
        (elt-ref %coin.30 color 1)
        (elt-ref %coin.30 value 2)))
 (circuit
   %coinCommitment.14
   ((%coin.31
      (tstruct
        ShieldedCoinInfo
        (nonce (tbytes 32))
        (color (tbytes 32))
        (value
          (tunsigned 340282366920938463463374607431768211455))))
     (%recipient.32
       (tstruct
         Either
         (is_left (tboolean))
         (left (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
         (right (tstruct ContractAddress (bytes (tbytes 32)))))))
   (tbytes 32)
   (call
     %persistentHash.33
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
          %coin.31 (elt-ref %recipient.32 is_left 0)
          (if (elt-ref %recipient.32 is_left 0)
              (elt-ref (elt-ref %recipient.32 left 1) bytes 0)
              (elt-ref (elt-ref %recipient.32 right 2) bytes 0)))))
 (circuit
   %coinNullifier.21
   ((%coin.34
      (tstruct
        ShieldedCoinInfo
        (nonce (tbytes 32))
        (color (tbytes 32))
        (value
          (tunsigned 340282366920938463463374607431768211455))))
     (%addr.35 (tstruct ContractAddress (bytes (tbytes 32)))))
   (tbytes 32)
   (call
     %persistentHash.33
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
               45 99 110 91 118 49 93)
          %coin.34 #f (elt-ref %addr.35 bytes 0))))
 (native
   %transientHash.26
   ((%value.36 (tvector 2 (tfield (field-native)))))
   (tfield (field-native)))
 (native
   %persistentHash.33
   ((%value.37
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
   %degradeToTransient.27
   ((%x.38 (tbytes 32)))
   (tfield (field-native)))
 (native
   %upgradeFromTransient.25
   ((%x.39 (tfield (field-native))))
   (tbytes 32))
 (native
   %createZswapInput.20
   ((%coin.40
      (tstruct QualifiedShieldedCoinInfo (nonce (tbytes 32))
        (color (tbytes 32))
        (value (tunsigned 340282366920938463463374607431768211455))
        (mt_index (tunsigned 18446744073709551615)))))
   (ttuple))
 (native
   %createZswapOutput.13
   ((%coin.41
      (tstruct
        ShieldedCoinInfo
        (nonce (tbytes 32))
        (color (tbytes 32))
        (value
          (tunsigned 340282366920938463463374607431768211455))))
     (%recipient.42
       (tstruct
         Either
         (is_left (tboolean))
         (left (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
         (right (tstruct ContractAddress (bytes (tbytes 32)))))))
   (ttuple))
 (circuit
   %deposit.0
   ((%coin.43
      (tstruct
        ShieldedCoinInfo
        (nonce (tbytes 32))
        (color (tbytes 32))
        (value
          (tunsigned 340282366920938463463374607431768211455)))))
   (ttuple)
   (seq (call %receiveShielded.10 %coin.43) (tuple)))
 (circuit
   %withdraw.1
   ((%qcoin.44
      (tstruct QualifiedShieldedCoinInfo (nonce (tbytes 32))
        (color (tbytes 32))
        (value (tunsigned 340282366920938463463374607431768211455))
        (mt_index (tunsigned 18446744073709551615))))
     (%recipient.45
       (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
     (%value.46
       (tunsigned 340282366920938463463374607431768211455)))
   (tstruct
     ShieldedSendResult
     (change
       (tstruct
         Maybe
         (is_some (tboolean))
         (value
           (tstruct
             ShieldedCoinInfo
             (nonce (tbytes 32))
             (color (tbytes 32))
             (value
               (tunsigned 340282366920938463463374607431768211455))))))
     (sent
       (tstruct
         ShieldedCoinInfo
         (nonce (tbytes 32))
         (color (tbytes 32))
         (value
           (tunsigned 340282366920938463463374607431768211455)))))
   (call
     %sendShielded.15
     %qcoin.44
     (call %left.6 %recipient.45)
     %value.46)))
