(program
  (type-descriptors (%descriptor.311 (tbytes 32))
    (%descriptor.312 (tfield (field-native)))
    (%descriptor.313
      (tstruct MerkleTreeDigest (field (tfield (field-native)))))
    (%descriptor.314 (tboolean))
    (%descriptor.315
      (tstruct
        MerkleTreePathEntry
        (sibling
          (tstruct MerkleTreeDigest (field (tfield (field-native)))))
        (goes_left (tboolean))))
    (%descriptor.316
      (tvector
        10
        (tstruct
          MerkleTreePathEntry
          (sibling
            (tstruct MerkleTreeDigest (field (tfield (field-native)))))
          (goes_left (tboolean)))))
    (%descriptor.317
      (tstruct
        MerkleTreePath
        (leaf (tbytes 32))
        (path
          (tvector
            10
            (tstruct
              MerkleTreePathEntry
              (sibling
                (tstruct MerkleTreeDigest (field (tfield (field-native)))))
              (goes_left (tboolean)))))))
    (%descriptor.318 (tvector 2 (tfield (field-native))))
    (%descriptor.319 (tbytes 6))
    (%descriptor.320
      (tstruct
        LeafPreimage
        (domain_sep (tbytes 6))
        (data (tbytes 32))))
    (%descriptor.321 (tunsigned 18446744073709551615))
    (%descriptor.322
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tbytes 32))))
    (%descriptor.323
      (tunsigned 340282366920938463463374607431768211455))
    (%descriptor.324
      (tstruct ContractAddress (bytes (tbytes 32))))
    (%descriptor.325 (tstruct UserAddress (bytes (tbytes 32))))
    (%descriptor.326
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ContractAddress (bytes (tbytes 32))))
        (right (tstruct UserAddress (bytes (tbytes 32))))))
    (%descriptor.327
      (tstruct
        Maybe
        (is_some (tboolean))
        (value
          (tstruct
            Either
            (is_left (tboolean))
            (left (tstruct ContractAddress (bytes (tbytes 32))))
            (right (tstruct UserAddress (bytes (tbytes 32))))))))
    (%descriptor.328 (tunsigned 255))
    (%descriptor.329 (tunsigned 4294967295)))
  (kernel-declaration (%kernel.3 () (Kernel)))
  (public-ledger-declaration
    ((%members.1 (0) (MerkleTree 10 (tbytes 32))))
    (constructor () (tuple)))
  (circuit
    %merkleTreePathRoot.4
    ((%path.5
       (tstruct
         MerkleTreePath
         (leaf (tbytes 32))
         (path
           (tvector
             10
             (tstruct
               MerkleTreePathEntry
               (sibling
                 (tstruct
                   MerkleTreeDigest
                   (field (tfield (field-native)))))
               (goes_left (tboolean))))))))
    (tstruct MerkleTreeDigest (field (tfield (field-native))))
    (new (tstruct
           MerkleTreeDigest
           (field (tfield (field-native))))
         (fold
           %merkleTreePathEntryRoot.6
           (call
             %degradeToTransient.7
             (call
               %persistentHash.8
               (new (tstruct
                      LeafPreimage
                      (domain_sep (tbytes 6))
                      (data (tbytes 32)))
                    #vu8(109 100 110 58 108 104)
                    (elt-ref %path.5 leaf 0))))
           (elt-ref %path.5 path 1))))
  (circuit
    %merkleTreePathEntryRoot.6
    ((%recursiveDigest.9 (tfield (field-native)))
      (%entry.10
        (tstruct
          MerkleTreePathEntry
          (sibling
            (tstruct MerkleTreeDigest (field (tfield (field-native)))))
          (goes_left (tboolean)))))
    (tfield (field-native))
    (seq (const
           (%#{left bhz0s7ugnexpi32o3avr18cq4-56741}.11
             (tfield (field-native)))
           (if (elt-ref %entry.10 goes_left 1)
               %recursiveDigest.9
               (elt-ref (elt-ref %entry.10 sibling 0) field 0)))
         (seq (const
                (%#{right bhz0s7ugnexpi32o3avr18cq4-56742}.12
                  (tfield (field-native)))
                (if (elt-ref %entry.10 goes_left 1)
                    (elt-ref (elt-ref %entry.10 sibling 0) field 0)
                    %recursiveDigest.9))
              (call
                %transientHash.13
                (tuple
                  %#{left bhz0s7ugnexpi32o3avr18cq4-56741}.11
                  %#{right bhz0s7ugnexpi32o3avr18cq4-56742}.12)))))
  (native
    %transientHash.13
    ((%value.14 (tvector 2 (tfield (field-native)))))
    (tfield (field-native)))
  (native
    %persistentHash.8
    ((%value.15
       (tstruct
         LeafPreimage
         (domain_sep (tbytes 6))
         (data (tbytes 32)))))
    (tbytes 32))
  (native
    %degradeToTransient.7
    ((%x.16 (tbytes 32)))
    (tfield (field-native)))
  (witness
    %membership.17
    ((%member.18 (tbytes 32)))
    (tstruct
      MerkleTreePath
      (leaf (tbytes 32))
      (path
        (tvector
          10
          (tstruct
            MerkleTreePathEntry
            (sibling
              (tstruct MerkleTreeDigest (field (tfield (field-native)))))
            (goes_left (tboolean)))))))
  (circuit
    %join.0
    ((%member.19 (tbytes 32)))
    (ttuple)
    (seq (public-ledger %members.1 (0) insert %member.19)
         (tuple)))
  (circuit
    %prove.2
    ((%member.20 (tbytes 32)))
    (ttuple)
    (seq (seq (const
                (%#{path jy43frqr2cjcl0j95ohljmefh-0}.21
                  (tstruct
                    MerkleTreePath
                    (leaf (tbytes 32))
                    (path
                      (tvector
                        10
                        (tstruct
                          MerkleTreePathEntry
                          (sibling
                            (tstruct
                              MerkleTreeDigest
                              (field (tfield (field-native)))))
                          (goes_left (tboolean)))))))
                (call %membership.17 %member.20))
              (seq (assert
                     (== (elt-ref
                           %#{path jy43frqr2cjcl0j95ohljmefh-0}.21
                           leaf
                           0)
                         %member.20)
                     "the path is for another leaf")
                   (seq (const
                          ((%tmp.22
                             (tstruct
                               MerkleTreeDigest
                               (field (tfield (field-native)))))))
                        (assert
                          (seq (= %tmp.22
                                  (call
                                    %merkleTreePathRoot.4
                                    %#{path jy43frqr2cjcl0j95ohljmefh-0}.21))
                               (public-ledger
                                 %members.1
                                 (0)
                                 checkRoot
                                 %tmp.22))
                          "not a member"))))
         (tuple))))
