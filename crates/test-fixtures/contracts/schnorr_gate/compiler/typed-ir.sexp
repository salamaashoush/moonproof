(program
  (type-descriptors (%descriptor.63 (tfield (field-native)))
    (%descriptor.64 (tpoint (curve-jubjub)))
    (%descriptor.65 (tunsigned 65535))
    (%descriptor.66 (tboolean))
    (%descriptor.67 (tfield (field-scalar (curve-jubjub))))
    (%descriptor.68 (tunsigned 18446744073709551615))
    (%descriptor.69 (tbytes 32))
    (%descriptor.70
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tbytes 32))))
    (%descriptor.71
      (tunsigned 340282366920938463463374607431768211455))
    (%descriptor.72
      (tstruct ContractAddress (bytes (tbytes 32))))
    (%descriptor.73 (tstruct UserAddress (bytes (tbytes 32))))
    (%descriptor.74
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ContractAddress (bytes (tbytes 32))))
        (right (tstruct UserAddress (bytes (tbytes 32))))))
    (%descriptor.75
      (tstruct
        Maybe
        (is_some (tboolean))
        (value
          (tstruct
            Either
            (is_left (tboolean))
            (left (tstruct ContractAddress (bytes (tbytes 32))))
            (right (tstruct UserAddress (bytes (tbytes 32))))))))
    (%descriptor.76 (tunsigned 255))
    (%descriptor.77 (tunsigned 4294967295)))
  (kernel-declaration (%kernel.2 () (Kernel)))
  (public-ledger-declaration
    ((%bumps.0 (0) (Counter)))
    (constructor () (tuple)))
  (native
    %jubjubPointX.3
    ((%pt.4 (tpoint (curve-jubjub))))
    (tfield (field-native)))
  (native
    %jubjubPointY.5
    ((%pt.6 (tpoint (curve-jubjub))))
    (tfield (field-native)))
  (native
    %ecAdd.7
    ((%a.8 (tpoint (curve-jubjub)))
      (%b.9 (tpoint (curve-jubjub))))
    (tpoint (curve-jubjub)))
  (native
    %ecMulGenerator.10
    ((%b.11 (tfield (field-scalar (curve-jubjub)))))
    (tpoint (curve-jubjub)))
  (native
    %constructJubjubPoint.12
    ((%x.13 (tfield (field-native)))
      (%y.14 (tfield (field-native))))
    (tpoint (curve-jubjub)))
  (circuit
    %gatedBump.1
    ((%s.30 (tfield (field-native))))
    (tboolean)
    (seq (const
           (%#{p efe5v6sro0pehq8xqjrqvfy9c-1}.31
             (tpoint (curve-jubjub)))
           (call
             %ecMulGenerator.10
             (cast-to-field
               (field-scalar (curve-jubjub))
               (tfield (field-native))
               %s.30)))
         (seq (const
                (%#{q efe5v6sro0pehq8xqjrqvfy9c-2}.32
                  (tpoint (curve-jubjub)))
                (call
                  %ecAdd.7
                  %#{p efe5v6sro0pehq8xqjrqvfy9c-1}.31
                  %#{p efe5v6sro0pehq8xqjrqvfy9c-1}.31))
              (seq (const
                     (%#{x efe5v6sro0pehq8xqjrqvfy9c-4}.33
                       (tfield (field-native)))
                     (call
                       %jubjubPointX.3
                       %#{q efe5v6sro0pehq8xqjrqvfy9c-2}.32))
                   (seq (const
                          (%#{y efe5v6sro0pehq8xqjrqvfy9c-5}.34
                            (tfield (field-native)))
                          (call
                            %jubjubPointY.5
                            %#{q efe5v6sro0pehq8xqjrqvfy9c-2}.32))
                        (seq (const
                               (%#{r efe5v6sro0pehq8xqjrqvfy9c-3}.35
                                 (tpoint (curve-jubjub)))
                               (call
                                 %constructJubjubPoint.12
                                 %#{x efe5v6sro0pehq8xqjrqvfy9c-4}.33
                                 %#{y efe5v6sro0pehq8xqjrqvfy9c-5}.34))
                             (seq (const
                                    (%#{ok efe5v6sro0pehq8xqjrqvfy9c-0}.36
                                      (tboolean))
                                    (== (call
                                          %jubjubPointX.3
                                          %#{r efe5v6sro0pehq8xqjrqvfy9c-3}.35)
                                        %#{x efe5v6sro0pehq8xqjrqvfy9c-4}.33))
                                  (seq (assert
                                         %#{ok efe5v6sro0pehq8xqjrqvfy9c-0}.36
                                         "round-trip constructJubjubPoint must preserve x")
                                       (seq (const
                                              (%tmp.37 (tunsigned 65535))
                                              (safe-cast
                                                (tunsigned 65535)
                                                (tunsigned 1)
                                                1))
                                            (public-ledger
                                              %bumps.0
                                              (0)
                                              increment
                                              %tmp.37))
                                       %#{ok efe5v6sro0pehq8xqjrqvfy9c-0}.36)))))))))
