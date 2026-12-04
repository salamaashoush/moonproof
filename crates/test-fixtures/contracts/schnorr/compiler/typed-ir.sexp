(program
  (type-descriptors (%descriptor.78 (tfield (field-scalar (curve-jubjub))))
    (%descriptor.79 (tpoint (curve-jubjub)))
    (%descriptor.80 (tfield (field-native)))
    (%descriptor.81 (tvector 3 (tfield (field-native))))
    (%descriptor.82
      (tstruct
        JubjubSchnorrSignature
        (announcement (tpoint (curve-jubjub)))
        (response (tfield (field-native)))))
    (%descriptor.83 (tboolean))
    (%descriptor.84
      (tstruct JubjubSchnorrHashInput (annX (tfield (field-native)))
        (annY (tfield (field-native))) (pkX (tfield (field-native)))
        (pkY (tfield (field-native)))
        (msg (tvector 3 (tfield (field-native))))))
    (%descriptor.85 (tunsigned 18446744073709551615))
    (%descriptor.86 (tbytes 32))
    (%descriptor.87
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tbytes 32))))
    (%descriptor.88
      (tunsigned 340282366920938463463374607431768211455))
    (%descriptor.89
      (tstruct ContractAddress (bytes (tbytes 32))))
    (%descriptor.90 (tstruct UserAddress (bytes (tbytes 32))))
    (%descriptor.91
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ContractAddress (bytes (tbytes 32))))
        (right (tstruct UserAddress (bytes (tbytes 32))))))
    (%descriptor.92
      (tstruct
        Maybe
        (is_some (tboolean))
        (value
          (tstruct
            Either
            (is_left (tboolean))
            (left (tstruct ContractAddress (bytes (tbytes 32))))
            (right (tstruct UserAddress (bytes (tbytes 32))))))))
    (%descriptor.93 (tunsigned 255))
    (%descriptor.94 (tunsigned 4294967295)))
  (kernel-declaration (%kernel.1 () (Kernel)))
  (public-ledger-declaration () (constructor () (tuple)))
  (circuit
    %jubjubSchnorrVerify.2
    ((%msg.3 (tvector 3 (tfield (field-native))))
      (%signature.4
        (tstruct
          JubjubSchnorrSignature
          (announcement (tpoint (curve-jubjub)))
          (response (tfield (field-native)))))
      (%pk.5 (tpoint (curve-jubjub))))
    (tboolean)
    (seq (assert
           (!= %pk.5 (default (tpoint (curve-jubjub))))
           "JubjubPoint identity is not a permitted jubjubSchnorrVerify verification key")
         (seq (const
                (%#{__compact_pattern_tmp4 bhz0s7ugnexpi32o3avr18cq4-56755}.6
                  (tstruct
                    JubjubSchnorrSignature
                    (announcement (tpoint (curve-jubjub)))
                    (response (tfield (field-native)))))
                %signature.4)
              (seq (const
                     (%#{announcement bhz0s7ugnexpi32o3avr18cq4-56756}.7
                       (tpoint (curve-jubjub)))
                     (elt-ref
                       %#{__compact_pattern_tmp4 bhz0s7ugnexpi32o3avr18cq4-56755}.6
                       announcement
                       0))
                   (seq (const
                          (%#{response bhz0s7ugnexpi32o3avr18cq4-56760}.8
                            (tfield (field-native)))
                          (elt-ref
                            %#{__compact_pattern_tmp4 bhz0s7ugnexpi32o3avr18cq4-56755}.6
                            response
                            1))
                        (seq (const
                               (%#{cNative bhz0s7ugnexpi32o3avr18cq4-56758}.9
                                 (tfield (field-native)))
                               (call
                                 %transientHash.10
                                 (new (tstruct JubjubSchnorrHashInput
                                        (annX (tfield (field-native)))
                                        (annY (tfield (field-native)))
                                        (pkX (tfield (field-native)))
                                        (pkY (tfield (field-native)))
                                        (msg (tvector
                                               3
                                               (tfield (field-native)))))
                                      (call
                                        %jubjubPointX.11
                                        %#{announcement bhz0s7ugnexpi32o3avr18cq4-56756}.7)
                                      (call
                                        %jubjubPointY.12
                                        %#{announcement bhz0s7ugnexpi32o3avr18cq4-56756}.7)
                                      (call %jubjubPointX.11 %pk.5)
                                      (call %jubjubPointY.12 %pk.5)
                                      %msg.3)))
                             (seq (const
                                    (%#{c bhz0s7ugnexpi32o3avr18cq4-56757}.13
                                      (tfield
                                        (field-scalar (curve-jubjub))))
                                    (cast-to-field
                                      (field-scalar (curve-jubjub))
                                      (tfield (field-native))
                                      %#{cNative bhz0s7ugnexpi32o3avr18cq4-56758}.9))
                                  (seq (const
                                         (%#{lhs bhz0s7ugnexpi32o3avr18cq4-56759}.14
                                           (tpoint (curve-jubjub)))
                                         (call
                                           %ecMulGenerator.18
                                           (cast-to-field
                                             (field-scalar (curve-jubjub))
                                             (tfield (field-native))
                                             %#{response bhz0s7ugnexpi32o3avr18cq4-56760}.8)))
                                       (seq (const
                                              (%#{rhs bhz0s7ugnexpi32o3avr18cq4-56761}.19
                                                (tpoint (curve-jubjub)))
                                              (call
                                                %ecAdd.23
                                                %#{announcement bhz0s7ugnexpi32o3avr18cq4-56756}.7
                                                (call
                                                  %ecMul.27
                                                  %pk.5
                                                  %#{c bhz0s7ugnexpi32o3avr18cq4-56757}.13)))
                                            (== %#{lhs bhz0s7ugnexpi32o3avr18cq4-56759}.14
                                                %#{rhs bhz0s7ugnexpi32o3avr18cq4-56761}.19))))))))))
  (native
    %transientHash.10
    ((%value.28
       (tstruct JubjubSchnorrHashInput (annX (tfield (field-native)))
         (annY (tfield (field-native))) (pkX (tfield (field-native)))
         (pkY (tfield (field-native)))
         (msg (tvector 3 (tfield (field-native)))))))
    (tfield (field-native)))
  (native
    %jubjubPointX.11
    ((%pt.29 (tpoint (curve-jubjub))))
    (tfield (field-native)))
  (native
    %jubjubPointY.12
    ((%pt.30 (tpoint (curve-jubjub))))
    (tfield (field-native)))
  (native
    %ecAdd.23
    ((%a.31 (tpoint (curve-jubjub)))
      (%b.32 (tpoint (curve-jubjub))))
    (tpoint (curve-jubjub)))
  (native
    %ecMul.27
    ((%a.33 (tpoint (curve-jubjub)))
      (%b.34 (tfield (field-scalar (curve-jubjub)))))
    (tpoint (curve-jubjub)))
  (native
    %ecMulGenerator.18
    ((%b.35 (tfield (field-scalar (curve-jubjub)))))
    (tpoint (curve-jubjub)))
  (circuit
    %verifySchnorrN3.0
    ((%msg.51 (tvector 3 (tfield (field-native))))
      (%sig.52
        (tstruct
          JubjubSchnorrSignature
          (announcement (tpoint (curve-jubjub)))
          (response (tfield (field-native)))))
      (%pk.53 (tpoint (curve-jubjub))))
    (tboolean)
    (call %jubjubSchnorrVerify.2 %msg.51 %sig.52 %pk.53)))
