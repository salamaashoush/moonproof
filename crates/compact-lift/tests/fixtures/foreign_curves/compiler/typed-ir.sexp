(program
 (type-descriptors (%descriptor.370 (tbytes 5))
  (%descriptor.371 (tpoint (curve-curve25519)))
  (%descriptor.372 (tfield (field-scalar (curve-curve25519))))
  (%descriptor.373
    (tstruct
      Ed25519Signature
      (r (tpoint (curve-curve25519)))
      (s (tfield (field-scalar (curve-curve25519))))))
  (%descriptor.374 (tboolean))
  (%descriptor.375 (tpoint (curve-secp256k1)))
  (%descriptor.376 (tbytes 20)) (%descriptor.377 (tbytes 32))
  (%descriptor.378 (tfield (field-scalar (curve-secp256k1))))
  (%descriptor.379
    (tstruct
      Secp256k1EcdsaSignature
      (r (tfield (field-scalar (curve-secp256k1))))
      (s (tfield (field-scalar (curve-secp256k1))))))
  (%descriptor.380 (tfield (field-scalar (curve-secp256r1))))
  (%descriptor.381
    (tstruct
      Secp256r1EcdsaSignature
      (r (tfield (field-scalar (curve-secp256r1))))
      (s (tfield (field-scalar (curve-secp256r1))))))
  (%descriptor.382 (tpoint (curve-secp256r1)))
  (%descriptor.383
    (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
  (%descriptor.384 (tbytes 64))
  (%descriptor.385 (tfield (field-base (curve-secp256r1))))
  (%descriptor.386 (tfield (field-base (curve-curve25519))))
  (%descriptor.387
    (ttuple (tfield (field-scalar (curve-secp256k1)))
      (tfield (field-base (curve-secp256r1)))
      (tfield (field-scalar (curve-curve25519)))
      (tfield (field-base (curve-curve25519))) (tbytes 32)))
  (%descriptor.388 (tfield (field-scalar (curve-jubjub))))
  (%descriptor.389 (tpoint (curve-jubjub)))
  (%descriptor.390 (tfield (field-native)))
  (%descriptor.391 (tvector 3 (tfield (field-native))))
  (%descriptor.392 (ttuple (tbytes 32) (tbytes 64)))
  (%descriptor.393
    (ttuple
      (tpoint (curve-curve25519))
      (tpoint (curve-curve25519))
      (tfield (field-base (curve-curve25519)))
      (tfield (field-base (curve-curve25519)))))
  (%descriptor.394
    (ttuple
      (tpoint (curve-secp256r1))
      (tpoint (curve-secp256r1))
      (tfield (field-base (curve-secp256r1)))
      (tfield (field-base (curve-secp256r1)))))
  (%descriptor.395 (tfield (field-base (curve-secp256k1))))
  (%descriptor.396
    (ttuple
      (tpoint (curve-secp256k1))
      (tpoint (curve-secp256k1))
      (tfield (field-base (curve-secp256k1)))
      (tfield (field-base (curve-secp256k1)))))
  (%descriptor.397
    (ttuple (tfield (field-base (curve-curve25519)))
      (tfield (field-base (curve-curve25519)))
      (tfield (field-base (curve-curve25519)))
      (tfield (field-base (curve-curve25519)))
      (tfield (field-base (curve-curve25519)))))
  (%descriptor.398
    (ttuple (tfield (field-scalar (curve-curve25519)))
      (tfield (field-scalar (curve-curve25519)))
      (tfield (field-scalar (curve-curve25519)))
      (tfield (field-scalar (curve-curve25519)))
      (tfield (field-scalar (curve-curve25519)))))
  (%descriptor.399
    (ttuple (tfield (field-base (curve-secp256r1)))
      (tfield (field-base (curve-secp256r1)))
      (tfield (field-base (curve-secp256r1)))
      (tfield (field-base (curve-secp256r1)))
      (tfield (field-base (curve-secp256r1)))))
  (%descriptor.400
    (ttuple (tfield (field-scalar (curve-secp256r1)))
      (tfield (field-scalar (curve-secp256r1)))
      (tfield (field-scalar (curve-secp256r1)))
      (tfield (field-scalar (curve-secp256r1)))
      (tfield (field-scalar (curve-secp256r1)))))
  (%descriptor.401
    (ttuple (tfield (field-base (curve-secp256k1)))
      (tfield (field-base (curve-secp256k1)))
      (tfield (field-base (curve-secp256k1)))
      (tfield (field-base (curve-secp256k1)))
      (tfield (field-base (curve-secp256k1)))))
  (%descriptor.402
    (ttuple (tfield (field-scalar (curve-secp256k1)))
      (tfield (field-scalar (curve-secp256k1)))
      (tfield (field-scalar (curve-secp256k1)))
      (tfield (field-scalar (curve-secp256k1)))
      (tfield (field-scalar (curve-secp256k1)))))
  (%descriptor.403
    (ttuple (tbytes 32) (tbytes 32) (tbytes 5)))
  (%descriptor.404 (tunsigned 255))
  (%descriptor.405 (tvector 32 (tunsigned 255)))
  (%descriptor.406
    (ttuple
      (tvector 32 (tunsigned 255))
      (tvector 32 (tunsigned 255))))
  (%descriptor.407 (tunsigned 18446744073709551615))
  (%descriptor.408
    (tstruct
      Either
      (is_left (tboolean))
      (left (tbytes 32))
      (right (tbytes 32))))
  (%descriptor.409
    (tunsigned 340282366920938463463374607431768211455))
  (%descriptor.410
    (tstruct ContractAddress (bytes (tbytes 32))))
  (%descriptor.411 (tstruct UserAddress (bytes (tbytes 32))))
  (%descriptor.412
    (tstruct
      Either
      (is_left (tboolean))
      (left (tstruct ContractAddress (bytes (tbytes 32))))
      (right (tstruct UserAddress (bytes (tbytes 32))))))
  (%descriptor.413
    (tstruct
      Maybe
      (is_some (tboolean))
      (value
        (tstruct
          Either
          (is_left (tboolean))
          (left (tstruct ContractAddress (bytes (tbytes 32))))
          (right (tstruct UserAddress (bytes (tbytes 32))))))))
  (%descriptor.414 (tunsigned 4294967295)))
 (kernel-declaration (%kernel.20 () (Kernel)))
 (public-ledger-declaration () (constructor () (tuple)))
 (circuit
   %reverseBytes32.21
   ((%b.22 (tbytes 32)))
   (tbytes 32)
   (seq (const
          (%#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23
            (tvector 32 (tunsigned 255)))
          (bytes->vector 32 %b.22))
        (vector->bytes
          32
          (vector
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 31)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 30)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 29)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 28)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 27)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 26)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 25)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 24)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 23)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 22)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 21)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 20)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 19)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 18)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 17)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 16)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 15)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 14)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 13)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 12)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 11)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 10)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 9)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 8)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 7)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 6)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 5)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 4)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 3)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 2)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 1)
           (tuple-ref %#{v bhz0s7ugnexpi32o3avr18cq4-56762}.23 0)))))
 (circuit
   %secp256k1EcdsaVerify.24
   ((%msgHash.25 (tbytes 32))
     (%sig.26
       (tstruct
         Secp256k1EcdsaSignature
         (r (tfield (field-scalar (curve-secp256k1))))
         (s (tfield (field-scalar (curve-secp256k1))))))
     (%pk.27 (tpoint (curve-secp256k1))))
   (tboolean)
   (seq (assert
          (!= %pk.27 (default (tpoint (curve-secp256k1))))
          "Secp256k1Point identity is not a permitted secp256k1EcdsaVerify verification key")
        (seq (const
               (%#{z bhz0s7ugnexpi32o3avr18cq4-56770}.28
                 (tfield (field-scalar (curve-secp256k1))))
               (cast-from-bytes
                 (tfield (field-scalar (curve-secp256k1)))
                 32
                 (call %reverseBytes32.21 %msgHash.25)))
             (seq (const
                    (%#{__compact_pattern_tmp3 bhz0s7ugnexpi32o3avr18cq4-56763}.29
                      (tstruct
                        Secp256k1EcdsaSignature
                        (r (tfield (field-scalar (curve-secp256k1))))
                        (s (tfield (field-scalar (curve-secp256k1))))))
                    %sig.26)
                  (seq (const
                         (%#{r bhz0s7ugnexpi32o3avr18cq4-56765}.30
                           (tfield (field-scalar (curve-secp256k1))))
                         (elt-ref
                           %#{__compact_pattern_tmp3 bhz0s7ugnexpi32o3avr18cq4-56763}.29
                           r
                           0))
                       (seq (const
                              (%#{s bhz0s7ugnexpi32o3avr18cq4-56766}.31
                                (tfield (field-scalar (curve-secp256k1))))
                              (elt-ref
                                %#{__compact_pattern_tmp3 bhz0s7ugnexpi32o3avr18cq4-56763}.29
                                s
                                1))
                            (seq (const
                                   (%#{w bhz0s7ugnexpi32o3avr18cq4-56769}.32
                                     (tfield
                                       (field-scalar (curve-secp256k1))))
                                   (call
                                     %inv.37
                                     %#{s bhz0s7ugnexpi32o3avr18cq4-56766}.31))
                                 (seq (const
                                        (%#{u1 bhz0s7ugnexpi32o3avr18cq4-56767}.39
                                          (tfield
                                            (field-scalar
                                              (curve-secp256k1))))
                                        (* (tfield
                                             (field-scalar
                                               (curve-secp256k1)))
                                           %#{z bhz0s7ugnexpi32o3avr18cq4-56770}.28
                                           %#{w bhz0s7ugnexpi32o3avr18cq4-56769}.32))
                                      (seq (const
                                             (%#{u2 bhz0s7ugnexpi32o3avr18cq4-56768}.40
                                               (tfield
                                                 (field-scalar
                                                   (curve-secp256k1))))
                                             (* (tfield
                                                  (field-scalar
                                                    (curve-secp256k1)))
                                                %#{r bhz0s7ugnexpi32o3avr18cq4-56765}.30
                                                %#{w bhz0s7ugnexpi32o3avr18cq4-56769}.32))
                                           (seq (const
                                                  (%#{point bhz0s7ugnexpi32o3avr18cq4-56764}.41
                                                    (tpoint
                                                      (curve-secp256k1)))
                                                  (call
                                                    %ecAdd.44
                                                    (call
                                                      %ecMulGenerator.48
                                                      %#{u1 bhz0s7ugnexpi32o3avr18cq4-56767}.39)
                                                    (call
                                                      %ecMul.52
                                                      %pk.27
                                                      %#{u2 bhz0s7ugnexpi32o3avr18cq4-56768}.40)))
                                                (== (cast-from-bytes
                                                      (tfield
                                                        (field-scalar
                                                          (curve-secp256k1)))
                                                      32
                                                      (field->bytes
                                                        32
                                                        (field-base
                                                          (curve-secp256k1))
                                                        (call
                                                          %secp256k1PointX.54
                                                          %#{point bhz0s7ugnexpi32o3avr18cq4-56764}.41)))
                                                    %#{r bhz0s7ugnexpi32o3avr18cq4-56765}.30)))))))))))
 (circuit
   %secp256k1BaseBigEndian.55
   ((%b.56 (tfield (field-base (curve-secp256k1)))))
   (tvector 32 (tunsigned 255))
   (seq (const
          (%#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57
            (tvector 32 (tunsigned 255)))
          (bytes->vector
            32
            (field->bytes 32 (field-base (curve-secp256k1)) %b.56)))
        (tuple
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 31)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 30)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 29)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 28)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 27)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 26)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 25)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 24)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 23)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 22)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 21)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 20)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 19)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 18)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 17)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 16)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 15)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 14)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 13)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 12)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 11)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 10)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 9)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 8)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 7)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 6)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 5)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 4)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 3)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 2)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 1)
         (tuple-ref %#{vec bhz0s7ugnexpi32o3avr18cq4-56771}.57 0))))
 (circuit
   %secp256k1EthereumAddress.58
   ((%pk.59 (tpoint (curve-secp256k1))))
   (tbytes 20)
   (seq (assert
          (!= %pk.59 (default (tpoint (curve-secp256k1))))
          "Secp256k1Point identity is not a permitted input to secp256k1EthereumAddress")
        (seq (const
               (%#{hash bhz0s7ugnexpi32o3avr18cq4-56772}.60 (tbytes 32))
               (call
                 %keccak256.61
                 (tuple
                   (call
                     %secp256k1BaseBigEndian.55
                     (call %secp256k1PointX.54 %pk.59))
                   (call
                     %secp256k1BaseBigEndian.55
                     (call %secp256k1PointY.62 %pk.59)))))
             (bytes-slice
               %#{hash bhz0s7ugnexpi32o3avr18cq4-56772}.60
               12
               20))))
 (circuit
   %secp256r1EcdsaVerify.63
   ((%msgHash.64 (tbytes 32))
     (%sig.65
       (tstruct
         Secp256r1EcdsaSignature
         (r (tfield (field-scalar (curve-secp256r1))))
         (s (tfield (field-scalar (curve-secp256r1))))))
     (%pk.66 (tpoint (curve-secp256r1))))
   (tboolean)
   (seq (assert
          (!= %pk.66 (default (tpoint (curve-secp256r1))))
          "Secp256r1Point identity is not a permitted secp256r1EcdsaVerify verification key")
        (seq (const
               (%#{z bhz0s7ugnexpi32o3avr18cq4-56780}.67
                 (tfield (field-scalar (curve-secp256r1))))
               (cast-from-bytes
                 (tfield (field-scalar (curve-secp256r1)))
                 32
                 (call %reverseBytes32.21 %msgHash.64)))
             (seq (const
                    (%#{__compact_pattern_tmp2 bhz0s7ugnexpi32o3avr18cq4-56773}.68
                      (tstruct
                        Secp256r1EcdsaSignature
                        (r (tfield (field-scalar (curve-secp256r1))))
                        (s (tfield (field-scalar (curve-secp256r1))))))
                    %sig.65)
                  (seq (const
                         (%#{r bhz0s7ugnexpi32o3avr18cq4-56775}.69
                           (tfield (field-scalar (curve-secp256r1))))
                         (elt-ref
                           %#{__compact_pattern_tmp2 bhz0s7ugnexpi32o3avr18cq4-56773}.68
                           r
                           0))
                       (seq (const
                              (%#{s bhz0s7ugnexpi32o3avr18cq4-56776}.70
                                (tfield (field-scalar (curve-secp256r1))))
                              (elt-ref
                                %#{__compact_pattern_tmp2 bhz0s7ugnexpi32o3avr18cq4-56773}.68
                                s
                                1))
                            (seq (const
                                   (%#{w bhz0s7ugnexpi32o3avr18cq4-56779}.71
                                     (tfield
                                       (field-scalar (curve-secp256r1))))
                                   (call
                                     %inv.35
                                     %#{s bhz0s7ugnexpi32o3avr18cq4-56776}.70))
                                 (seq (const
                                        (%#{u1 bhz0s7ugnexpi32o3avr18cq4-56777}.72
                                          (tfield
                                            (field-scalar
                                              (curve-secp256r1))))
                                        (* (tfield
                                             (field-scalar
                                               (curve-secp256r1)))
                                           %#{z bhz0s7ugnexpi32o3avr18cq4-56780}.67
                                           %#{w bhz0s7ugnexpi32o3avr18cq4-56779}.71))
                                      (seq (const
                                             (%#{u2 bhz0s7ugnexpi32o3avr18cq4-56778}.73
                                               (tfield
                                                 (field-scalar
                                                   (curve-secp256r1))))
                                             (* (tfield
                                                  (field-scalar
                                                    (curve-secp256r1)))
                                                %#{r bhz0s7ugnexpi32o3avr18cq4-56775}.69
                                                %#{w bhz0s7ugnexpi32o3avr18cq4-56779}.71))
                                           (seq (const
                                                  (%#{point bhz0s7ugnexpi32o3avr18cq4-56774}.74
                                                    (tpoint
                                                      (curve-secp256r1)))
                                                  (call
                                                    %ecAdd.43
                                                    (call
                                                      %ecMulGenerator.47
                                                      %#{u1 bhz0s7ugnexpi32o3avr18cq4-56777}.72)
                                                    (call
                                                      %ecMul.51
                                                      %pk.66
                                                      %#{u2 bhz0s7ugnexpi32o3avr18cq4-56778}.73)))
                                                (== (cast-from-bytes
                                                      (tfield
                                                        (field-scalar
                                                          (curve-secp256r1)))
                                                      32
                                                      (field->bytes
                                                        32
                                                        (field-base
                                                          (curve-secp256r1))
                                                        (call
                                                          %secp256r1PointX.75
                                                          %#{point bhz0s7ugnexpi32o3avr18cq4-56774}.74)))
                                                    %#{r bhz0s7ugnexpi32o3avr18cq4-56775}.69)))))))))))
 (circuit
   %curve25519BaseIsOdd.76
   ((%x.77 (tfield (field-base (curve-curve25519)))))
   (tboolean)
   (seq (const
          (%#{b bhz0s7ugnexpi32o3avr18cq4-56781}.78 (tunsigned 255))
          (tuple-ref
            (bytes->vector
              32
              (field->bytes 32 (field-base (curve-curve25519)) %x.77))
            0))
        (seq (const
               (%#{b6 bhz0s7ugnexpi32o3avr18cq4-56787}.79 (tunsigned 255))
               (if (>= %#{b bhz0s7ugnexpi32o3avr18cq4-56781}.78
                       (safe-cast (tunsigned 255) (tunsigned 128) 128))
                   (seq (assert
                          (>= %#{b bhz0s7ugnexpi32o3avr18cq4-56781}.78
                              (safe-cast
                                (tunsigned 255)
                                (tunsigned 128)
                                128))
                          "result of subtraction would be negative")
                        (- (tunsigned 255)
                           %#{b bhz0s7ugnexpi32o3avr18cq4-56781}.78
                           (safe-cast
                             (tunsigned 255)
                             (tunsigned 128)
                             128)))
                   %#{b bhz0s7ugnexpi32o3avr18cq4-56781}.78))
             (seq (const
                    (%#{b5 bhz0s7ugnexpi32o3avr18cq4-56786}.80
                      (tunsigned 255))
                    (if (>= %#{b6 bhz0s7ugnexpi32o3avr18cq4-56787}.79
                            (safe-cast (tunsigned 255) (tunsigned 64) 64))
                        (seq (assert
                               (>= %#{b6 bhz0s7ugnexpi32o3avr18cq4-56787}.79
                                   (safe-cast
                                     (tunsigned 255)
                                     (tunsigned 64)
                                     64))
                               "result of subtraction would be negative")
                             (- (tunsigned 255)
                                %#{b6 bhz0s7ugnexpi32o3avr18cq4-56787}.79
                                (safe-cast
                                  (tunsigned 255)
                                  (tunsigned 64)
                                  64)))
                        %#{b6 bhz0s7ugnexpi32o3avr18cq4-56787}.79))
                  (seq (const
                         (%#{b4 bhz0s7ugnexpi32o3avr18cq4-56785}.81
                           (tunsigned 255))
                         (if (>= %#{b5 bhz0s7ugnexpi32o3avr18cq4-56786}.80
                                 (safe-cast
                                   (tunsigned 255)
                                   (tunsigned 32)
                                   32))
                             (seq (assert
                                    (>= %#{b5 bhz0s7ugnexpi32o3avr18cq4-56786}.80
                                        (safe-cast
                                          (tunsigned 255)
                                          (tunsigned 32)
                                          32))
                                    "result of subtraction would be negative")
                                  (- (tunsigned 255)
                                     %#{b5 bhz0s7ugnexpi32o3avr18cq4-56786}.80
                                     (safe-cast
                                       (tunsigned 255)
                                       (tunsigned 32)
                                       32)))
                             %#{b5 bhz0s7ugnexpi32o3avr18cq4-56786}.80))
                       (seq (const
                              (%#{b3 bhz0s7ugnexpi32o3avr18cq4-56784}.82
                                (tunsigned 255))
                              (if (>= %#{b4 bhz0s7ugnexpi32o3avr18cq4-56785}.81
                                      (safe-cast
                                        (tunsigned 255)
                                        (tunsigned 16)
                                        16))
                                  (seq (assert
                                         (>= %#{b4 bhz0s7ugnexpi32o3avr18cq4-56785}.81
                                             (safe-cast
                                               (tunsigned 255)
                                               (tunsigned 16)
                                               16))
                                         "result of subtraction would be negative")
                                       (- (tunsigned 255)
                                          %#{b4 bhz0s7ugnexpi32o3avr18cq4-56785}.81
                                          (safe-cast
                                            (tunsigned 255)
                                            (tunsigned 16)
                                            16)))
                                  %#{b4 bhz0s7ugnexpi32o3avr18cq4-56785}.81))
                            (seq (const
                                   (%#{b2 bhz0s7ugnexpi32o3avr18cq4-56783}.83
                                     (tunsigned 255))
                                   (if (>= %#{b3 bhz0s7ugnexpi32o3avr18cq4-56784}.82
                                           (safe-cast
                                             (tunsigned 255)
                                             (tunsigned 8)
                                             8))
                                       (seq (assert
                                              (>= %#{b3 bhz0s7ugnexpi32o3avr18cq4-56784}.82
                                                  (safe-cast
                                                    (tunsigned 255)
                                                    (tunsigned 8)
                                                    8))
                                              "result of subtraction would be negative")
                                            (- (tunsigned 255)
                                               %#{b3 bhz0s7ugnexpi32o3avr18cq4-56784}.82
                                               (safe-cast
                                                 (tunsigned 255)
                                                 (tunsigned 8)
                                                 8)))
                                       %#{b3 bhz0s7ugnexpi32o3avr18cq4-56784}.82))
                                 (seq (const
                                        (%#{b1 bhz0s7ugnexpi32o3avr18cq4-56782}.84
                                          (tunsigned 255))
                                        (if (>= %#{b2 bhz0s7ugnexpi32o3avr18cq4-56783}.83
                                                (safe-cast
                                                  (tunsigned 255)
                                                  (tunsigned 4)
                                                  4))
                                            (seq (assert
                                                   (>= %#{b2 bhz0s7ugnexpi32o3avr18cq4-56783}.83
                                                       (safe-cast
                                                         (tunsigned 255)
                                                         (tunsigned 4)
                                                         4))
                                                   "result of subtraction would be negative")
                                                 (- (tunsigned 255)
                                                    %#{b2 bhz0s7ugnexpi32o3avr18cq4-56783}.83
                                                    (safe-cast
                                                      (tunsigned 255)
                                                      (tunsigned 4)
                                                      4)))
                                            %#{b2 bhz0s7ugnexpi32o3avr18cq4-56783}.83))
                                      (== (if (>= %#{b1 bhz0s7ugnexpi32o3avr18cq4-56782}.84
                                                  (safe-cast
                                                    (tunsigned 255)
                                                    (tunsigned 2)
                                                    2))
                                              (seq (assert
                                                     (>= %#{b1 bhz0s7ugnexpi32o3avr18cq4-56782}.84
                                                         (safe-cast
                                                           (tunsigned 255)
                                                           (tunsigned 2)
                                                           2))
                                                     "result of subtraction would be negative")
                                                   (- (tunsigned 255)
                                                      %#{b1 bhz0s7ugnexpi32o3avr18cq4-56782}.84
                                                      (safe-cast
                                                        (tunsigned 255)
                                                        (tunsigned 2)
                                                        2)))
                                              %#{b1 bhz0s7ugnexpi32o3avr18cq4-56782}.84)
                                          (safe-cast
                                            (tunsigned 255)
                                            (tunsigned 1)
                                            1))))))))))
 (circuit
   %ed25519Encode.85
   ((%p.86 (tpoint (curve-curve25519))))
   (tbytes 32)
   (seq (const
          (%#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87
            (tvector 32 (tunsigned 255)))
          (bytes->vector
            32
            (field->bytes
              32
              (field-base (curve-curve25519))
              (call %curve25519PointY.88 %p.86))))
        (seq (const
               (%#{sign bhz0s7ugnexpi32o3avr18cq4-56788}.89
                 (tunsigned 128))
               (if (call
                     %curve25519BaseIsOdd.76
                     (call %curve25519PointX.90 %p.86))
                   128
                   (safe-cast (tunsigned 128) (tunsigned 0) 0)))
             (vector->bytes
               32
               (vector
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 0)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 1)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 2)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 3)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 4)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 5)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 6)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 7)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 8)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 9)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 10)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 11)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 12)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 13)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 14)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 15)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 16)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 17)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 18)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 19)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 20)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 21)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 22)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 23)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 24)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 25)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 26)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 27)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 28)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 29)
                (tuple-ref %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87 30)
                (downcast-unsigned
                  383
                  255
                  (+ (tunsigned 383)
                     (safe-cast
                       (tunsigned 383)
                       (tunsigned 255)
                       (tuple-ref
                         %#{y bhz0s7ugnexpi32o3avr18cq4-56789}.87
                         31))
                     (safe-cast
                       (tunsigned 383)
                       (tunsigned 128)
                       %#{sign bhz0s7ugnexpi32o3avr18cq4-56788}.89))))))))
 (circuit
   %ed25519Verify.91
   ((%msg.92 (tbytes 5))
     (%sig.93
       (tstruct
         Ed25519Signature
         (r (tpoint (curve-curve25519)))
         (s (tfield (field-scalar (curve-curve25519))))))
     (%pk.94 (tpoint (curve-curve25519))))
   (tboolean)
   (seq (assert
          (!= (field->bytes
                32
                (field-base (curve-curve25519))
                (call %curve25519PointX.90 %pk.94))
              #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                   0 0 0 0))
          "Curve25519Point identity is not a permitted ed25519Verify verification key")
        (seq (const
               (%#{__compact_pattern_tmp1 bhz0s7ugnexpi32o3avr18cq4-56790}.95
                 (tstruct
                   Ed25519Signature
                   (r (tpoint (curve-curve25519)))
                   (s (tfield (field-scalar (curve-curve25519))))))
               %sig.93)
             (seq (const
                    (%#{r bhz0s7ugnexpi32o3avr18cq4-56792}.96
                      (tpoint (curve-curve25519)))
                    (elt-ref
                      %#{__compact_pattern_tmp1 bhz0s7ugnexpi32o3avr18cq4-56790}.95
                      r
                      0))
                  (seq (const
                         (%#{s bhz0s7ugnexpi32o3avr18cq4-56793}.97
                           (tfield (field-scalar (curve-curve25519))))
                         (elt-ref
                           %#{__compact_pattern_tmp1 bhz0s7ugnexpi32o3avr18cq4-56790}.95
                           s
                           1))
                       (seq (const
                              (%#{k bhz0s7ugnexpi32o3avr18cq4-56791}.98
                                (tfield (field-scalar (curve-curve25519))))
                              (cast-from-bytes
                                (tfield (field-scalar (curve-curve25519)))
                                64
                                (call
                                  %sha512.99
                                  (tuple
                                    (call
                                      %ed25519Encode.85
                                      %#{r bhz0s7ugnexpi32o3avr18cq4-56792}.96)
                                    (call %ed25519Encode.85 %pk.94)
                                    %msg.92))))
                            (== (call
                                  %ecMulGenerator.46
                                  %#{s bhz0s7ugnexpi32o3avr18cq4-56793}.97)
                                (call
                                  %ecAdd.42
                                  %#{r bhz0s7ugnexpi32o3avr18cq4-56792}.96
                                  (call
                                    %ecMul.50
                                    %pk.94
                                    %#{k bhz0s7ugnexpi32o3avr18cq4-56791}.98)))))))))
 (native
   %keccak256.100
   ((%value.101 (tvector 3 (tfield (field-native)))))
   (tbytes 32))
 (native
   %keccak256.61
   ((%value.102
      (ttuple
        (tvector 32 (tunsigned 255))
        (tvector 32 (tunsigned 255)))))
   (tbytes 32))
 (native %sha512.103 ((%value.104 (tbytes 5))) (tbytes 64))
 (native
   %sha512.99
   ((%value.105 (ttuple (tbytes 32) (tbytes 32) (tbytes 5))))
   (tbytes 64))
 (native
   %neg.106
   ((%s.107 (tfield (field-base (curve-secp256k1)))))
   (tfield (field-base (curve-secp256k1))))
 (native
   %inv.38
   ((%s.108 (tfield (field-base (curve-secp256k1)))))
   (tfield (field-base (curve-secp256k1))))
 (native
   %neg.109
   ((%s.110 (tfield (field-scalar (curve-secp256k1)))))
   (tfield (field-scalar (curve-secp256k1))))
 (native
   %inv.37
   ((%s.111 (tfield (field-scalar (curve-secp256k1)))))
   (tfield (field-scalar (curve-secp256k1))))
 (native
   %neg.112
   ((%s.113 (tfield (field-base (curve-secp256r1)))))
   (tfield (field-base (curve-secp256r1))))
 (native
   %inv.36
   ((%s.114 (tfield (field-base (curve-secp256r1)))))
   (tfield (field-base (curve-secp256r1))))
 (native
   %neg.115
   ((%s.116 (tfield (field-scalar (curve-secp256r1)))))
   (tfield (field-scalar (curve-secp256r1))))
 (native
   %inv.35
   ((%s.117 (tfield (field-scalar (curve-secp256r1)))))
   (tfield (field-scalar (curve-secp256r1))))
 (native
   %neg.118
   ((%s.119 (tfield (field-base (curve-curve25519)))))
   (tfield (field-base (curve-curve25519))))
 (native
   %inv.34
   ((%s.120 (tfield (field-base (curve-curve25519)))))
   (tfield (field-base (curve-curve25519))))
 (native
   %neg.121
   ((%s.122 (tfield (field-scalar (curve-curve25519)))))
   (tfield (field-scalar (curve-curve25519))))
 (native
   %inv.33
   ((%s.123 (tfield (field-scalar (curve-curve25519)))))
   (tfield (field-scalar (curve-curve25519))))
 (native
   %ecNeg.126
   ((%a.127 (tpoint (curve-jubjub))))
   (tpoint (curve-jubjub)))
 (native
   %ecMulGenerator.49
   ((%b.130 (tfield (field-scalar (curve-jubjub)))))
   (tpoint (curve-jubjub)))
 (native
   %secp256k1PointX.54
   ((%pt.131 (tpoint (curve-secp256k1))))
   (tfield (field-base (curve-secp256k1))))
 (native
   %secp256k1PointY.62
   ((%pt.132 (tpoint (curve-secp256k1))))
   (tfield (field-base (curve-secp256k1))))
 (native
   %ecAdd.44
   ((%a.133 (tpoint (curve-secp256k1)))
     (%b.134 (tpoint (curve-secp256k1))))
   (tpoint (curve-secp256k1)))
 (native
   %ecMul.52
   ((%a.135 (tpoint (curve-secp256k1)))
     (%b.136 (tfield (field-scalar (curve-secp256k1)))))
   (tpoint (curve-secp256k1)))
 (native
   %ecMulGenerator.48
   ((%b.137 (tfield (field-scalar (curve-secp256k1)))))
   (tpoint (curve-secp256k1)))
 (native
   %secp256r1PointX.75
   ((%pt.138 (tpoint (curve-secp256r1))))
   (tfield (field-base (curve-secp256r1))))
 (native
   %secp256r1PointY.139
   ((%pt.140 (tpoint (curve-secp256r1))))
   (tfield (field-base (curve-secp256r1))))
 (native
   %ecAdd.43
   ((%a.141 (tpoint (curve-secp256r1)))
     (%b.142 (tpoint (curve-secp256r1))))
   (tpoint (curve-secp256r1)))
 (native
   %ecMul.51
   ((%a.143 (tpoint (curve-secp256r1)))
     (%b.144 (tfield (field-scalar (curve-secp256r1)))))
   (tpoint (curve-secp256r1)))
 (native
   %ecMulGenerator.47
   ((%b.145 (tfield (field-scalar (curve-secp256r1)))))
   (tpoint (curve-secp256r1)))
 (native
   %curve25519PointX.90
   ((%pt.146 (tpoint (curve-curve25519))))
   (tfield (field-base (curve-curve25519))))
 (native
   %curve25519PointY.88
   ((%pt.147 (tpoint (curve-curve25519))))
   (tfield (field-base (curve-curve25519))))
 (native
   %ecAdd.42
   ((%a.148 (tpoint (curve-curve25519)))
     (%b.149 (tpoint (curve-curve25519))))
   (tpoint (curve-curve25519)))
 (native
   %ecMul.50
   ((%a.150 (tpoint (curve-curve25519)))
     (%b.151 (tfield (field-scalar (curve-curve25519)))))
   (tpoint (curve-curve25519)))
 (native
   %ecMulGenerator.46
   ((%b.152 (tfield (field-scalar (curve-curve25519)))))
   (tpoint (curve-curve25519)))
 (native
   %ownPublicKey.153
   ()
   (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
 (circuit
   %k1BaseOps.8
   ((%a.154 (tfield (field-base (curve-secp256k1))))
     (%b.155 (tfield (field-base (curve-secp256k1)))))
   (ttuple (tfield (field-base (curve-secp256k1)))
     (tfield (field-base (curve-secp256k1)))
     (tfield (field-base (curve-secp256k1)))
     (tfield (field-base (curve-secp256k1)))
     (tfield (field-base (curve-secp256k1))))
   (tuple (+ (tfield (field-base (curve-secp256k1))) %a.154 %b.155)
     (- (tfield (field-base (curve-secp256k1))) %a.154 %b.155)
     (* (tfield (field-base (curve-secp256k1))) %a.154 %b.155)
     (call %neg.106 %a.154) (call %inv.38 %b.155)))
 (circuit
   %k1ScalarOps.11
   ((%a.156 (tfield (field-scalar (curve-secp256k1))))
     (%b.157 (tfield (field-scalar (curve-secp256k1)))))
   (ttuple (tfield (field-scalar (curve-secp256k1)))
     (tfield (field-scalar (curve-secp256k1)))
     (tfield (field-scalar (curve-secp256k1)))
     (tfield (field-scalar (curve-secp256k1)))
     (tfield (field-scalar (curve-secp256k1))))
   (tuple (+ (tfield (field-scalar (curve-secp256k1))) %a.156 %b.157)
     (- (tfield (field-scalar (curve-secp256k1))) %a.156 %b.157)
     (* (tfield (field-scalar (curve-secp256k1))) %a.156 %b.157)
     (call %neg.109 %a.156) (call %inv.37 %b.157)))
 (circuit
   %r1BaseOps.13
   ((%a.158 (tfield (field-base (curve-secp256r1))))
     (%b.159 (tfield (field-base (curve-secp256r1)))))
   (ttuple (tfield (field-base (curve-secp256r1)))
     (tfield (field-base (curve-secp256r1)))
     (tfield (field-base (curve-secp256r1)))
     (tfield (field-base (curve-secp256r1)))
     (tfield (field-base (curve-secp256r1))))
   (tuple (+ (tfield (field-base (curve-secp256r1))) %a.158 %b.159)
     (- (tfield (field-base (curve-secp256r1))) %a.158 %b.159)
     (* (tfield (field-base (curve-secp256r1))) %a.158 %b.159)
     (call %neg.112 %a.158) (call %inv.36 %b.159)))
 (circuit
   %r1ScalarOps.16
   ((%a.160 (tfield (field-scalar (curve-secp256r1))))
     (%b.161 (tfield (field-scalar (curve-secp256r1)))))
   (ttuple (tfield (field-scalar (curve-secp256r1)))
     (tfield (field-scalar (curve-secp256r1)))
     (tfield (field-scalar (curve-secp256r1)))
     (tfield (field-scalar (curve-secp256r1)))
     (tfield (field-scalar (curve-secp256r1))))
   (tuple (+ (tfield (field-scalar (curve-secp256r1))) %a.160 %b.161)
     (- (tfield (field-scalar (curve-secp256r1))) %a.160 %b.161)
     (* (tfield (field-scalar (curve-secp256r1))) %a.160 %b.161)
     (call %neg.115 %a.160) (call %inv.35 %b.161)))
 (circuit
   %c25519BaseOps.0
   ((%a.162 (tfield (field-base (curve-curve25519))))
     (%b.163 (tfield (field-base (curve-curve25519)))))
   (ttuple (tfield (field-base (curve-curve25519)))
     (tfield (field-base (curve-curve25519)))
     (tfield (field-base (curve-curve25519)))
     (tfield (field-base (curve-curve25519)))
     (tfield (field-base (curve-curve25519))))
   (tuple (+ (tfield (field-base (curve-curve25519))) %a.162 %b.163)
     (- (tfield (field-base (curve-curve25519))) %a.162 %b.163)
     (* (tfield (field-base (curve-curve25519))) %a.162 %b.163)
     (call %neg.118 %a.162) (call %inv.34 %b.163)))
 (circuit
   %c25519ScalarOps.3
   ((%a.164 (tfield (field-scalar (curve-curve25519))))
     (%b.165 (tfield (field-scalar (curve-curve25519)))))
   (ttuple (tfield (field-scalar (curve-curve25519)))
     (tfield (field-scalar (curve-curve25519)))
     (tfield (field-scalar (curve-curve25519)))
     (tfield (field-scalar (curve-curve25519)))
     (tfield (field-scalar (curve-curve25519))))
   (tuple
     (+ (tfield (field-scalar (curve-curve25519))) %a.164 %b.165)
     (- (tfield (field-scalar (curve-curve25519))) %a.164 %b.165)
     (* (tfield (field-scalar (curve-curve25519))) %a.164 %b.165)
     (call %neg.121 %a.164) (call %inv.33 %b.165)))
 (circuit
   %k1Points.10
   ((%s.166 (tfield (field-scalar (curve-secp256k1))))
     (%t.167 (tfield (field-scalar (curve-secp256k1)))))
   (ttuple
     (tpoint (curve-secp256k1))
     (tpoint (curve-secp256k1))
     (tfield (field-base (curve-secp256k1)))
     (tfield (field-base (curve-secp256k1))))
   (seq (const
          (%#{p f0febmgczohg6plh9vsjgfb0m-0}.168
            (tpoint (curve-secp256k1)))
          (call %ecMulGenerator.48 %s.166))
        (seq (const
               (%#{q f0febmgczohg6plh9vsjgfb0m-1}.169
                 (tpoint (curve-secp256k1)))
               (call
                 %ecMul.52
                 %#{p f0febmgczohg6plh9vsjgfb0m-0}.168
                 %t.167))
             (seq (const
                    (%#{r f0febmgczohg6plh9vsjgfb0m-2}.170
                      (tpoint (curve-secp256k1)))
                    (call
                      %ecAdd.44
                      %#{p f0febmgczohg6plh9vsjgfb0m-0}.168
                      %#{q f0febmgczohg6plh9vsjgfb0m-1}.169))
                  (tuple
                    %#{q f0febmgczohg6plh9vsjgfb0m-1}.169
                    %#{r f0febmgczohg6plh9vsjgfb0m-2}.170
                    (call
                      %secp256k1PointX.54
                      %#{r f0febmgczohg6plh9vsjgfb0m-2}.170)
                    (call
                      %secp256k1PointY.62
                      %#{r f0febmgczohg6plh9vsjgfb0m-2}.170))))))
 (circuit
   %k1Identity.9
   ((%s.171 (tfield (field-scalar (curve-secp256k1)))))
   (tpoint (curve-secp256k1))
   (call
     %ecAdd.44
     (call %ecMulGenerator.48 %s.171)
     (call %ecMulGenerator.48 (call %neg.109 %s.171))))
 (circuit
   %r1Points.15
   ((%s.172 (tfield (field-scalar (curve-secp256r1))))
     (%t.173 (tfield (field-scalar (curve-secp256r1)))))
   (ttuple
     (tpoint (curve-secp256r1))
     (tpoint (curve-secp256r1))
     (tfield (field-base (curve-secp256r1)))
     (tfield (field-base (curve-secp256r1))))
   (seq (const
          (%#{p f0febmgczohg6plh9vsjgfb0m-3}.174
            (tpoint (curve-secp256r1)))
          (call %ecMulGenerator.47 %s.172))
        (seq (const
               (%#{q f0febmgczohg6plh9vsjgfb0m-4}.175
                 (tpoint (curve-secp256r1)))
               (call
                 %ecMul.51
                 %#{p f0febmgczohg6plh9vsjgfb0m-3}.174
                 %t.173))
             (seq (const
                    (%#{r f0febmgczohg6plh9vsjgfb0m-5}.176
                      (tpoint (curve-secp256r1)))
                    (call
                      %ecAdd.43
                      %#{p f0febmgczohg6plh9vsjgfb0m-3}.174
                      %#{q f0febmgczohg6plh9vsjgfb0m-4}.175))
                  (tuple
                    %#{q f0febmgczohg6plh9vsjgfb0m-4}.175
                    %#{r f0febmgczohg6plh9vsjgfb0m-5}.176
                    (call
                      %secp256r1PointX.75
                      %#{r f0febmgczohg6plh9vsjgfb0m-5}.176)
                    (call
                      %secp256r1PointY.139
                      %#{r f0febmgczohg6plh9vsjgfb0m-5}.176))))))
 (circuit
   %r1Identity.14
   ((%s.177 (tfield (field-scalar (curve-secp256r1)))))
   (tpoint (curve-secp256r1))
   (call
     %ecAdd.43
     (call %ecMulGenerator.47 %s.177)
     (call %ecMulGenerator.47 (call %neg.115 %s.177))))
 (circuit
   %c25519Points.2
   ((%s.178 (tfield (field-scalar (curve-curve25519))))
     (%t.179 (tfield (field-scalar (curve-curve25519)))))
   (ttuple
     (tpoint (curve-curve25519))
     (tpoint (curve-curve25519))
     (tfield (field-base (curve-curve25519)))
     (tfield (field-base (curve-curve25519))))
   (seq (const
          (%#{p f0febmgczohg6plh9vsjgfb0m-6}.180
            (tpoint (curve-curve25519)))
          (call %ecMulGenerator.46 %s.178))
        (seq (const
               (%#{q f0febmgczohg6plh9vsjgfb0m-7}.181
                 (tpoint (curve-curve25519)))
               (call
                 %ecMul.50
                 %#{p f0febmgczohg6plh9vsjgfb0m-6}.180
                 %t.179))
             (seq (const
                    (%#{r f0febmgczohg6plh9vsjgfb0m-8}.182
                      (tpoint (curve-curve25519)))
                    (call
                      %ecAdd.42
                      %#{p f0febmgczohg6plh9vsjgfb0m-6}.180
                      %#{q f0febmgczohg6plh9vsjgfb0m-7}.181))
                  (tuple
                    %#{q f0febmgczohg6plh9vsjgfb0m-7}.181
                    %#{r f0febmgczohg6plh9vsjgfb0m-8}.182
                    (call
                      %curve25519PointX.90
                      %#{r f0febmgczohg6plh9vsjgfb0m-8}.182)
                    (call
                      %curve25519PointY.88
                      %#{r f0febmgczohg6plh9vsjgfb0m-8}.182))))))
 (circuit
   %c25519Identity.1
   ((%s.183 (tfield (field-scalar (curve-curve25519)))))
   (tpoint (curve-curve25519))
   (call
     %ecAdd.42
     (call %ecMulGenerator.46 %s.183)
     (call %ecMulGenerator.46 (call %neg.121 %s.183))))
 (circuit
   %jubjubNeg.7
   ((%s.184 (tfield (field-scalar (curve-jubjub)))))
   (tpoint (curve-jubjub))
   (call %ecNeg.126 (call %ecMulGenerator.49 %s.184)))
 (circuit
   %hashes.6
   ((%v.185 (tvector 3 (tfield (field-native))))
     (%b.186 (tbytes 5)))
   (ttuple (tbytes 32) (tbytes 64))
   (tuple
     (call %keccak256.100 %v.185)
     (call %sha512.103 %b.186)))
 (circuit
   %myKey.12
   ()
   (tstruct ZswapCoinPublicKey (bytes (tbytes 32)))
   (call %ownPublicKey.153))
 (circuit
   %casts.4
   ((%b.187 (tbytes 32))
     (%w.188 (tbytes 64))
     (%x.189 (tfield (field-base (curve-secp256r1)))))
   (ttuple (tfield (field-scalar (curve-secp256k1)))
     (tfield (field-base (curve-secp256r1)))
     (tfield (field-scalar (curve-curve25519)))
     (tfield (field-base (curve-curve25519))) (tbytes 32))
   (tuple
     (cast-from-bytes
       (tfield (field-scalar (curve-secp256k1)))
       32
       %b.187)
     (cast-from-bytes
       (tfield (field-base (curve-secp256r1)))
       32
       %b.187)
     (cast-from-bytes
       (tfield (field-scalar (curve-curve25519)))
       64
       %w.188)
     (cast-from-bytes
       (tfield (field-base (curve-curve25519)))
       32
       %b.187)
     (field->bytes 32 (field-base (curve-secp256r1)) %x.189)))
 (circuit
   %verifyK1.18
   ((%h.190 (tbytes 32))
     (%sig.191
       (tstruct
         Secp256k1EcdsaSignature
         (r (tfield (field-scalar (curve-secp256k1))))
         (s (tfield (field-scalar (curve-secp256k1))))))
     (%pk.192 (tpoint (curve-secp256k1))))
   (tboolean)
   (call %secp256k1EcdsaVerify.24 %h.190 %sig.191 %pk.192))
 (circuit
   %verifyR1.19
   ((%h.193 (tbytes 32))
     (%sig.194
       (tstruct
         Secp256r1EcdsaSignature
         (r (tfield (field-scalar (curve-secp256r1))))
         (s (tfield (field-scalar (curve-secp256r1))))))
     (%pk.195 (tpoint (curve-secp256r1))))
   (tboolean)
   (call %secp256r1EcdsaVerify.63 %h.193 %sig.194 %pk.195))
 (circuit
   %verifyEd.17
   ((%msg.196 (tbytes 5))
     (%sig.197
       (tstruct
         Ed25519Signature
         (r (tpoint (curve-curve25519)))
         (s (tfield (field-scalar (curve-curve25519))))))
     (%pk.198 (tpoint (curve-curve25519))))
   (tboolean)
   (call %ed25519Verify.91 %msg.196 %sig.197 %pk.198))
 (circuit
   %ethAddress.5
   ((%pk.199 (tpoint (curve-secp256k1))))
   (tbytes 20)
   (call %secp256k1EthereumAddress.58 %pk.199)))
