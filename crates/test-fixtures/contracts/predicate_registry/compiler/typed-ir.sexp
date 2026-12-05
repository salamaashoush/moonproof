(program
 (type-descriptors (%descriptor.1464 (tboolean))
  (%descriptor.1465 (tbytes 32))
  (%descriptor.1466
    (tstruct ContractAddress (bytes (tbytes 32))))
  (%descriptor.1467
    (tstruct
      Either
      (is_left (tboolean))
      (left (tbytes 32))
      (right (tstruct ContractAddress (bytes (tbytes 32))))))
  (%descriptor.1468 (tunsigned 255))
  (%descriptor.1469 (tunsigned 65535))
  (%descriptor.1470 (tfield (field-native)))
  (%descriptor.1471
    (tstruct MerkleTreeDigest (field (tfield (field-native)))))
  (%descriptor.1472
    (tstruct
      MerkleTreePathEntry
      (sibling
        (tstruct MerkleTreeDigest (field (tfield (field-native)))))
      (goes_left (tboolean))))
  (%descriptor.1473
    (tvector
      8
      (tstruct
        MerkleTreePathEntry
        (sibling
          (tstruct MerkleTreeDigest (field (tfield (field-native)))))
        (goes_left (tboolean)))))
  (%descriptor.1474
    (tstruct
      MerkleTreePath
      (leaf (tbytes 32))
      (path
        (tvector
          8
          (tstruct
            MerkleTreePathEntry
            (sibling
              (tstruct MerkleTreeDigest (field (tfield (field-native)))))
            (goes_left (tboolean)))))))
  (%descriptor.1475 (tvector 1 (tbytes 32)))
  (%descriptor.1476 (tvector 2 (tbytes 32)))
  (%descriptor.1477 (tvector 3 (tbytes 32)))
  (%descriptor.1478 (tvector 2 (tfield (field-native))))
  (%descriptor.1479 (tbytes 6))
  (%descriptor.1480
    (tstruct
      LeafPreimage
      (domain_sep (tbytes 6))
      (data (tbytes 32))))
  (%descriptor.1481 (tunsigned 18446744073709551615))
  (%descriptor.1482
    (tstruct
      Either
      (is_left (tboolean))
      (left (tbytes 32))
      (right (tbytes 32))))
  (%descriptor.1483
    (tunsigned 340282366920938463463374607431768211455))
  (%descriptor.1484 (tstruct UserAddress (bytes (tbytes 32))))
  (%descriptor.1485
    (tstruct
      Either
      (is_left (tboolean))
      (left (tstruct ContractAddress (bytes (tbytes 32))))
      (right (tstruct UserAddress (bytes (tbytes 32))))))
  (%descriptor.1486
    (tstruct
      Maybe
      (is_some (tboolean))
      (value
        (tstruct
          Either
          (is_left (tboolean))
          (left (tstruct ContractAddress (bytes (tbytes 32))))
          (right (tstruct UserAddress (bytes (tbytes 32))))))))
  (%descriptor.1487 (tunsigned 4294967295)))
 (kernel-declaration (%kernel.17 () (Kernel)))
 (public-ledger-declaration
   ((%_isInitialized.37 (0) (__compact_Cell (tboolean)))
     (%_owner.38
       (1)
       (__compact_Cell
         (tstruct
           Either
           (is_left (tboolean))
           (left (tbytes 32))
           (right (tstruct ContractAddress (bytes (tbytes 32)))))))
     (%_isPaused.64 (2) (__compact_Cell (tboolean)))
     (%attestations.9 (3) (Set (tbytes 32)))
     (%attestTree.7 (4) (HistoricMerkleTree 32 (tbytes 32)))
     (%attestCount.2 (5) (Counter))
     (%nullifiers.12 (6) (Set (tbytes 32))))
   (constructor
     ((%initialOwner.78
        (tstruct
          Either
          (is_left (tboolean))
          (left (tbytes 32))
          (right (tstruct ContractAddress (bytes (tbytes 32)))))))
     (seq (call %initialize.40 %initialOwner.78) (tuple))))
 (export-typedef
   ZswapCoinPublicKey
   ()
   (tstruct ZswapCoinPublicKey (bytes (tbytes 32))))
 (export-typedef
   ContractAddress
   ()
   (tstruct ContractAddress (bytes (tbytes 32))))
 (export-typedef
   Either
   (A B)
   (tstruct Either (is_left (tboolean)) (left A) (right B)))
 (export-typedef
   Maybe
   (T)
   (tstruct Maybe (is_some (tboolean)) (value T)))
 (circuit
   %merkleTreePathRoot.18
   ((%path.19
      (tstruct
        MerkleTreePath
        (leaf (tbytes 32))
        (path
          (tvector
            8
            (tstruct
              MerkleTreePathEntry
              (sibling
                (tstruct MerkleTreeDigest (field (tfield (field-native)))))
              (goes_left (tboolean))))))))
   (tstruct MerkleTreeDigest (field (tfield (field-native))))
   (new (tstruct
          MerkleTreeDigest
          (field (tfield (field-native))))
        (fold
          %merkleTreePathEntryRoot.20
          (call
            %degradeToTransient.21
            (call
              %persistentHash.22
              (new (tstruct
                     LeafPreimage
                     (domain_sep (tbytes 6))
                     (data (tbytes 32)))
                   #vu8(109 100 110 58 108 104)
                   (elt-ref %path.19 leaf 0))))
          (elt-ref %path.19 path 1))))
 (circuit
   %merkleTreePathEntryRoot.20
   ((%recursiveDigest.23 (tfield (field-native)))
     (%entry.24
       (tstruct
         MerkleTreePathEntry
         (sibling
           (tstruct MerkleTreeDigest (field (tfield (field-native)))))
         (goes_left (tboolean)))))
   (tfield (field-native))
   (seq (const
          (%#{left bhz0s7ugnexpi32o3avr18cq4-56741}.25
            (tfield (field-native)))
          (if (elt-ref %entry.24 goes_left 1)
              %recursiveDigest.23
              (elt-ref (elt-ref %entry.24 sibling 0) field 0)))
        (seq (const
               (%#{right bhz0s7ugnexpi32o3avr18cq4-56742}.26
                 (tfield (field-native)))
               (if (elt-ref %entry.24 goes_left 1)
                   (elt-ref (elt-ref %entry.24 sibling 0) field 0)
                   %recursiveDigest.23))
             (call
               %transientHash.27
               (tuple
                 %#{left bhz0s7ugnexpi32o3avr18cq4-56741}.25
                 %#{right bhz0s7ugnexpi32o3avr18cq4-56742}.26)))))
 (native
   %transientHash.27
   ((%value.28 (tvector 2 (tfield (field-native)))))
   (tfield (field-native)))
 (native
   %persistentHash.22
   ((%value.29
      (tstruct
        LeafPreimage
        (domain_sep (tbytes 6))
        (data (tbytes 32)))))
   (tbytes 32))
 (native
   %persistentHash.30
   ((%value.31 (tvector 2 (tbytes 32))))
   (tbytes 32))
 (native
   %persistentHash.32
   ((%value.33 (tvector 3 (tbytes 32))))
   (tbytes 32))
 (native
   %persistentHash.34
   ((%value.35 (tvector 1 (tbytes 32))))
   (tbytes 32))
 (native
   %degradeToTransient.21
   ((%x.36 (tbytes 32)))
   (tfield (field-native)))
 (witness %wit_OwnableSK.39 () (tbytes 32))
 (circuit
   %initialize.40
   ((%initialOwner.41
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tstruct ContractAddress (bytes (tbytes 32)))))))
   (ttuple)
   (seq (call %assertNotInitialized.42)
        (public-ledger %_isInitialized.37 (0) write #t)
        (assert
          (not (call %isTargetZero.43 %initialOwner.41))
          "Ownable: invalid initial owner")
        (call %_transferOwnership.44 %initialOwner.41) (tuple)))
 (circuit
   %assertInitialized.45
   ()
   (ttuple)
   (seq (assert
          (public-ledger %_isInitialized.37 (0) read)
          "Ownable: contract not initialized")
        (tuple)))
 (circuit
   %assertNotInitialized.42
   ()
   (ttuple)
   (seq (assert
          (not (public-ledger %_isInitialized.37 (0) read))
          "Ownable: contract already initialized")
        (tuple)))
 (circuit
   %owner.46
   ()
   (tstruct
     Either
     (is_left (tboolean))
     (left (tbytes 32))
     (right (tstruct ContractAddress (bytes (tbytes 32)))))
   (seq (call %assertInitialized.45)
        (public-ledger %_owner.38 (1) read)))
 (circuit
   %transferOwnership.47
   ((%newOwner.48
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tstruct ContractAddress (bytes (tbytes 32)))))))
   (ttuple)
   (seq (seq (call %assertInitialized.45)
             (seq (const
                    (%#{isContractAddr ho1tgjnojkifeet2cwqrl10ji-20}.49
                      (tboolean))
                    (not (elt-ref %newOwner.48 is_left 0)))
                  (seq (assert
                         (not %#{isContractAddr ho1tgjnojkifeet2cwqrl10ji-20}.49)
                         "Ownable: unsafe ownership transfer")
                       (call %_unsafeTransferOwnership.50 %newOwner.48))))
        (tuple)))
 (circuit
   %_unsafeTransferOwnership.50
   ((%newOwner.51
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tstruct ContractAddress (bytes (tbytes 32)))))))
   (ttuple)
   (seq (call %assertInitialized.45) (call %assertOnlyOwner.52)
        (assert
          (not (call %isTargetZero.43 %newOwner.51))
          "Ownable: invalid new owner")
        (call %_unsafeUncheckedTransferOwnership.53 %newOwner.51)
        (tuple)))
 (circuit
   %assertOnlyOwner.52
   ()
   (ttuple)
   (seq (call %assertInitialized.45)
        (if (elt-ref (public-ledger %_owner.38 (1) read) is_left 0)
            (assert
              (== (call %_computeAccountId.54)
                  (elt-ref (public-ledger %_owner.38 (1) read) left 1))
              "Ownable: caller is not the owner")
            (assert
              #f
              "Ownable: contract address owner authentication is not yet supported"))
        (tuple)))
 (circuit
   %_transferOwnership.44
   ((%newOwner.55
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tstruct ContractAddress (bytes (tbytes 32)))))))
   (ttuple)
   (seq (seq (call %assertInitialized.45)
             (seq (const
                    (%#{isContractAddr ho1tgjnojkifeet2cwqrl10ji-22}.56
                      (tboolean))
                    (not (elt-ref %newOwner.55 is_left 0)))
                  (seq (assert
                         (not %#{isContractAddr ho1tgjnojkifeet2cwqrl10ji-22}.56)
                         "Ownable: unsafe ownership transfer")
                       (call
                         %_unsafeUncheckedTransferOwnership.53
                         %newOwner.55))))
        (tuple)))
 (circuit
   %_unsafeUncheckedTransferOwnership.53
   ((%newOwner.57
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tstruct ContractAddress (bytes (tbytes 32)))))))
   (ttuple)
   (seq (seq (call %assertInitialized.45)
             (seq (const
                    (%#{canonAcct ho1tgjnojkifeet2cwqrl10ji-21}.58
                      (tstruct
                        Either
                        (is_left (tboolean))
                        (left (tbytes 32))
                        (right
                          (tstruct ContractAddress (bytes (tbytes 32))))))
                    (call %canonicalize.59 %newOwner.57))
                  (public-ledger
                    %_owner.38
                    (1)
                    write
                    %#{canonAcct ho1tgjnojkifeet2cwqrl10ji-21}.58)))
        (tuple)))
 (circuit
   %_computeAccountId.54
   ()
   (tbytes 32)
   (call %computeAccountId.60 (call %wit_OwnableSK.39)))
 (circuit
   %canonicalize.59
   ((%value.61
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tstruct ContractAddress (bytes (tbytes 32)))))))
   (tstruct
     Either
     (is_left (tboolean))
     (left (tbytes 32))
     (right (tstruct ContractAddress (bytes (tbytes 32)))))
   (if (elt-ref %value.61 is_left 0)
       (new (tstruct
              Either
              (is_left (tboolean))
              (left (tbytes 32))
              (right (tstruct ContractAddress (bytes (tbytes 32)))))
            #t
            (elt-ref %value.61 left 1)
            (default (tstruct ContractAddress (bytes (tbytes 32)))))
       (new (tstruct
              Either
              (is_left (tboolean))
              (left (tbytes 32))
              (right (tstruct ContractAddress (bytes (tbytes 32)))))
            #f
            (default (tbytes 32))
            (elt-ref %value.61 right 2))))
 (circuit
   %isTargetZero.43
   ((%target.62
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tstruct ContractAddress (bytes (tbytes 32)))))))
   (tboolean)
   (if (elt-ref %target.62 is_left 0)
       (== (elt-ref %target.62 left 1) (default (tbytes 32)))
       (== (elt-ref %target.62 right 2)
           (default (tstruct ContractAddress (bytes (tbytes 32)))))))
 (circuit
   %computeAccountId.60
   ((%secretKey.63 (tbytes 32)))
   (tbytes 32)
   (call %persistentHash.34 (tuple %secretKey.63)))
 (circuit
   %isPaused.65
   ()
   (tboolean)
   (public-ledger %_isPaused.64 (2) read))
 (circuit
   %assertPaused.66
   ()
   (ttuple)
   (seq (assert
          (public-ledger %_isPaused.64 (2) read)
          "Pausable: not paused")
        (tuple)))
 (circuit
   %assertNotPaused.67
   ()
   (ttuple)
   (seq (assert
          (not (public-ledger %_isPaused.64 (2) read))
          "Pausable: paused")
        (tuple)))
 (circuit
   %_pause.68
   ()
   (ttuple)
   (seq (call %assertNotPaused.67)
        (public-ledger %_isPaused.64 (2) write #t)
        (tuple)))
 (circuit
   %_unpause.69
   ()
   (ttuple)
   (seq (call %assertPaused.66)
        (public-ledger %_isPaused.64 (2) write #f)
        (tuple)))
 (witness %ageValue.70 () (tunsigned 65535))
 (witness %emailVerifiedFlag.71 () (tunsigned 255))
 (witness %kycLevel.72 () (tunsigned 255))
 (witness %personhoodSecret.73 () (tbytes 32))
 (witness %residentCountry.74 () (tbytes 32))
 (witness %nationalityCode.75 () (tbytes 32))
 (witness %verifierIdHash.76 () (tbytes 32))
 (witness
   %allowedCountryPath.77
   ()
   (tstruct
     MerkleTreePath
     (leaf (tbytes 32))
     (path
       (tvector
         8
         (tstruct
           MerkleTreePathEntry
           (sibling
             (tstruct MerkleTreeDigest (field (tfield (field-native)))))
           (goes_left (tboolean)))))))
 (circuit
   %keyOf.79
   ((%tag.80 (tbytes 32))
     (%dRootHash.81 (tbytes 32))
     (%dParam.82 (tbytes 32)))
   (tbytes 32)
   (call
     %persistentHash.32
     (tuple %tag.80 %dRootHash.81 %dParam.82)))
 (circuit
   %record.83
   ((%key.84 (tbytes 32)))
   (ttuple)
   (seq (if (not (public-ledger
                   %attestations.9
                   (3)
                   member
                   %key.84))
            (seq (public-ledger %attestations.9 (3) insert %key.84)
                 (public-ledger %attestTree.7 (4) insert %key.84)
                 (seq (const
                        (%tmp.122 (tunsigned 65535))
                        (safe-cast (tunsigned 65535) (tunsigned 1) 1))
                      (public-ledger
                        %attestCount.2
                        (5)
                        increment
                        %tmp.122))))
        (tuple)))
 (circuit
   %attestAgeGte.0
   ((%rootHash.85 (tbytes 32))
     (%threshold.86 (tunsigned 65535)))
   (ttuple)
   (seq (seq (call %assertNotPaused.67)
             (assert
               (!= %rootHash.85
                   #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                        0 0 0 0 0 0))
               "zero rootHash")
             (seq (const
                    (%#{age ho1tgjnojkifeet2cwqrl10ji-0}.87
                      (tunsigned 65535))
                    (call %ageValue.70))
                  (seq (assert
                         (>= %#{age ho1tgjnojkifeet2cwqrl10ji-0}.87
                             %threshold.86)
                         "age below threshold")
                       (call
                         %record.83
                         (call
                           %keyOf.79
                           #vu8(112 114 101 100 114 58 97 116 116 101 115
                                116 58 97 103 101 58 0 0 0 0 0 0 0 0 0 0 0
                                0 0 0 0)
                           %rootHash.85
                           (field->bytes
                             32
                             (field-native)
                             (safe-cast
                               (tfield (field-native))
                               (tunsigned 65535)
                               %threshold.86)))))))
        (tuple)))
 (circuit
   %attestAgeRange.1
   ((%rootHash.88 (tbytes 32))
     (%minAge.89 (tunsigned 65535))
     (%maxAge.90 (tunsigned 65535)))
   (ttuple)
   (seq (seq (call %assertNotPaused.67)
             (assert
               (!= %rootHash.88
                   #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                        0 0 0 0 0 0))
               "zero rootHash")
             (assert (<= %minAge.89 %maxAge.90) "min must be <= max")
             (seq (const
                    (%#{age ho1tgjnojkifeet2cwqrl10ji-1}.91
                      (tunsigned 65535))
                    (call %ageValue.70))
                  (seq (assert
                         (>= %#{age ho1tgjnojkifeet2cwqrl10ji-1}.91
                             %minAge.89)
                         "age below minimum")
                       (assert
                         (<= %#{age ho1tgjnojkifeet2cwqrl10ji-1}.91
                             %maxAge.90)
                         "age above maximum")
                       (seq (const
                              (%#{minBytes ho1tgjnojkifeet2cwqrl10ji-3}.92
                                (tbytes 32))
                              (field->bytes
                                32
                                (field-native)
                                (safe-cast
                                  (tfield (field-native))
                                  (tunsigned 65535)
                                  %minAge.89)))
                            (seq (const
                                   (%#{maxBytes ho1tgjnojkifeet2cwqrl10ji-2}.93
                                     (tbytes 32))
                                   (field->bytes
                                     32
                                     (field-native)
                                     (safe-cast
                                       (tfield (field-native))
                                       (tunsigned 65535)
                                       %maxAge.90)))
                                 (seq (const
                                        (%#{param ho1tgjnojkifeet2cwqrl10ji-4}.94
                                          (tbytes 32))
                                        (call
                                          %persistentHash.30
                                          (tuple
                                            %#{minBytes ho1tgjnojkifeet2cwqrl10ji-3}.92
                                            %#{maxBytes ho1tgjnojkifeet2cwqrl10ji-2}.93)))
                                      (call
                                        %record.83
                                        (call
                                          %keyOf.79
                                          #vu8(112 114 101 100 114 58 97
                                               116 116 101 115 116 58 97
                                               103 101 114 110 103 58 0 0 0
                                               0 0 0 0 0 0 0 0 0)
                                          %rootHash.88
                                          %#{param ho1tgjnojkifeet2cwqrl10ji-4}.94))))))))
        (tuple)))
 (circuit
   %attestEmailVerified.3
   ((%rootHash.95 (tbytes 32)))
   (ttuple)
   (seq (seq (call %assertNotPaused.67)
             (assert
               (!= %rootHash.95
                   #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                        0 0 0 0 0 0))
               "zero rootHash")
             (seq (const
                    (%#{flag ho1tgjnojkifeet2cwqrl10ji-5}.96
                      (tunsigned 255))
                    (call %emailVerifiedFlag.71))
                  (seq (assert
                         (>= %#{flag ho1tgjnojkifeet2cwqrl10ji-5}.96
                             (safe-cast (tunsigned 255) (tunsigned 1) 1))
                         "email not verified by provider")
                       (call
                         %record.83
                         (call
                           %keyOf.79
                           #vu8(112 114 101 100 114 58 97 116 116 101 115
                                116 58 101 109 97 105 108 58 0 0 0 0 0 0 0
                                0 0 0 0 0 0)
                           %rootHash.95
                           #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                                0 0 0 0 0 0 0 0 0 0))))))
        (tuple)))
 (circuit
   %attestKycGte.4
   ((%rootHash.97 (tbytes 32)) (%threshold.98 (tunsigned 255)))
   (ttuple)
   (seq (seq (call %assertNotPaused.67)
             (assert
               (!= %rootHash.97
                   #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                        0 0 0 0 0 0))
               "zero rootHash")
             (seq (const
                    (%#{lvl ho1tgjnojkifeet2cwqrl10ji-6}.99
                      (tunsigned 255))
                    (call %kycLevel.72))
                  (seq (assert
                         (>= %#{lvl ho1tgjnojkifeet2cwqrl10ji-6}.99
                             %threshold.98)
                         "kyc below threshold")
                       (call
                         %record.83
                         (call
                           %keyOf.79
                           #vu8(112 114 101 100 114 58 97 116 116 101 115
                                116 58 107 121 99 58 0 0 0 0 0 0 0 0 0 0 0
                                0 0 0 0)
                           %rootHash.97
                           (field->bytes
                             32
                             (field-native)
                             (safe-cast
                               (tfield (field-native))
                               (tunsigned 255)
                               %threshold.98)))))))
        (tuple)))
 (circuit
   %attestUniquePersonhood.8
   ((%rootHash.100 (tbytes 32))
     (%epoch.101 (tbytes 32))
     (%appId.102 (tbytes 32)))
   (ttuple)
   (seq (seq (call %assertNotPaused.67)
             (assert
               (!= %rootHash.100
                   #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                        0 0 0 0 0 0))
               "zero rootHash")
             (seq (const
                    (%#{secret ho1tgjnojkifeet2cwqrl10ji-9}.103
                      (tbytes 32))
                    (call %personhoodSecret.73))
                  (seq (const
                         (%#{nullifier ho1tgjnojkifeet2cwqrl10ji-7}.104
                           (tbytes 32))
                         (call
                           %persistentHash.32
                           (tuple
                             %#{secret ho1tgjnojkifeet2cwqrl10ji-9}.103
                             %epoch.101
                             %appId.102)))
                       (seq (assert
                              (not (public-ledger
                                     %nullifiers.12
                                     (6)
                                     member
                                     %#{nullifier ho1tgjnojkifeet2cwqrl10ji-7}.104))
                              "personhood replay")
                            (public-ledger
                              %nullifiers.12
                              (6)
                              insert
                              %#{nullifier ho1tgjnojkifeet2cwqrl10ji-7}.104)
                            (seq (const
                                   (%#{param ho1tgjnojkifeet2cwqrl10ji-8}.105
                                     (tbytes 32))
                                   (call
                                     %persistentHash.30
                                     (tuple %epoch.101 %appId.102)))
                                 (call
                                   %record.83
                                   (call
                                     %keyOf.79
                                     #vu8(112 114 101 100 114 58 97 116 116
                                          101 115 116 58 117 110 105 113 58
                                          0 0 0 0 0 0 0 0 0 0 0 0 0 0)
                                     %rootHash.100
                                     %#{param ho1tgjnojkifeet2cwqrl10ji-8}.105)))))))
        (tuple)))
 (circuit
   %attestResidencyIn.6
   ((%rootHash.106 (tbytes 32)) (%setHash.107 (tbytes 32)))
   (ttuple)
   (seq (seq (call %assertNotPaused.67)
             (assert
               (!= %rootHash.106
                   #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                        0 0 0 0 0 0))
               "zero rootHash")
             (assert
               (!= %setHash.107
                   #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                        0 0 0 0 0 0))
               "zero setHash")
             (seq (const
                    (%#{country ho1tgjnojkifeet2cwqrl10ji-11}.108
                      (tbytes 32))
                    (call %residentCountry.74))
                  (seq (const
                         (%#{vId ho1tgjnojkifeet2cwqrl10ji-14}.109
                           (tbytes 32))
                         (call %verifierIdHash.76))
                       (seq (const
                              (%#{path ho1tgjnojkifeet2cwqrl10ji-12}.110
                                (tstruct
                                  MerkleTreePath
                                  (leaf (tbytes 32))
                                  (path
                                    (tvector
                                      8
                                      (tstruct
                                        MerkleTreePathEntry
                                        (sibling
                                          (tstruct
                                            MerkleTreeDigest
                                            (field
                                              (tfield (field-native)))))
                                        (goes_left (tboolean)))))))
                              (call %allowedCountryPath.77))
                            (seq (assert
                                   (!= %#{country ho1tgjnojkifeet2cwqrl10ji-11}.108
                                       #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                                            0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                                            0))
                                   "no residence country in credential")
                                 (assert
                                   (!= %#{vId ho1tgjnojkifeet2cwqrl10ji-14}.109
                                       #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                                            0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                                            0))
                                   "missing verifierIdHash")
                                 (assert
                                   (== (elt-ref
                                         %#{path ho1tgjnojkifeet2cwqrl10ji-12}.110
                                         leaf
                                         0)
                                       %#{country ho1tgjnojkifeet2cwqrl10ji-11}.108)
                                   "merkle path leaf != residence country")
                                 (seq (const
                                        (%#{rootDigest ho1tgjnojkifeet2cwqrl10ji-13}.111
                                          (tstruct
                                            MerkleTreeDigest
                                            (field
                                              (tfield (field-native)))))
                                        (call
                                          %merkleTreePathRoot.18
                                          %#{path ho1tgjnojkifeet2cwqrl10ji-12}.110))
                                      (seq (const
                                             (%#{computed ho1tgjnojkifeet2cwqrl10ji-10}.112
                                               (tbytes 32))
                                             (call
                                               %persistentHash.30
                                               (tuple
                                                 %#{vId ho1tgjnojkifeet2cwqrl10ji-14}.109
                                                 (field->bytes
                                                   32
                                                   (field-native)
                                                   (elt-ref
                                                     %#{rootDigest ho1tgjnojkifeet2cwqrl10ji-13}.111
                                                     field
                                                     0)))))
                                           (seq (assert
                                                  (== %setHash.107
                                                      %#{computed ho1tgjnojkifeet2cwqrl10ji-10}.112)
                                                  "setHash mismatch")
                                                (call
                                                  %record.83
                                                  (call
                                                    %keyOf.79
                                                    #vu8(112 114 101 100
                                                         114 58 97 116 116
                                                         101 115 116 58 114
                                                         101 115 105 110 58
                                                         0 0 0 0 0 0 0 0 0
                                                         0 0 0 0)
                                                    %rootHash.106
                                                    %setHash.107))))))))))
        (tuple)))
 (circuit
   %attestNationalityIn.5
   ((%rootHash.113 (tbytes 32)) (%setHash.114 (tbytes 32)))
   (ttuple)
   (seq (seq (call %assertNotPaused.67)
             (assert
               (!= %rootHash.113
                   #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                        0 0 0 0 0 0))
               "zero rootHash")
             (assert
               (!= %setHash.114
                   #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                        0 0 0 0 0 0))
               "zero setHash")
             (seq (const
                    (%#{country ho1tgjnojkifeet2cwqrl10ji-16}.115
                      (tbytes 32))
                    (call %nationalityCode.75))
                  (seq (const
                         (%#{vId ho1tgjnojkifeet2cwqrl10ji-19}.116
                           (tbytes 32))
                         (call %verifierIdHash.76))
                       (seq (const
                              (%#{path ho1tgjnojkifeet2cwqrl10ji-17}.117
                                (tstruct
                                  MerkleTreePath
                                  (leaf (tbytes 32))
                                  (path
                                    (tvector
                                      8
                                      (tstruct
                                        MerkleTreePathEntry
                                        (sibling
                                          (tstruct
                                            MerkleTreeDigest
                                            (field
                                              (tfield (field-native)))))
                                        (goes_left (tboolean)))))))
                              (call %allowedCountryPath.77))
                            (seq (assert
                                   (!= %#{country ho1tgjnojkifeet2cwqrl10ji-16}.115
                                       #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                                            0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                                            0))
                                   "no nationality in credential")
                                 (assert
                                   (!= %#{vId ho1tgjnojkifeet2cwqrl10ji-19}.116
                                       #vu8(0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                                            0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
                                            0))
                                   "missing verifierIdHash")
                                 (assert
                                   (== (elt-ref
                                         %#{path ho1tgjnojkifeet2cwqrl10ji-17}.117
                                         leaf
                                         0)
                                       %#{country ho1tgjnojkifeet2cwqrl10ji-16}.115)
                                   "merkle path leaf != nationality")
                                 (seq (const
                                        (%#{rootDigest ho1tgjnojkifeet2cwqrl10ji-18}.118
                                          (tstruct
                                            MerkleTreeDigest
                                            (field
                                              (tfield (field-native)))))
                                        (call
                                          %merkleTreePathRoot.18
                                          %#{path ho1tgjnojkifeet2cwqrl10ji-17}.117))
                                      (seq (const
                                             (%#{computed ho1tgjnojkifeet2cwqrl10ji-15}.119
                                               (tbytes 32))
                                             (call
                                               %persistentHash.30
                                               (tuple
                                                 %#{vId ho1tgjnojkifeet2cwqrl10ji-19}.116
                                                 (field->bytes
                                                   32
                                                   (field-native)
                                                   (elt-ref
                                                     %#{rootDigest ho1tgjnojkifeet2cwqrl10ji-18}.118
                                                     field
                                                     0)))))
                                           (seq (assert
                                                  (== %setHash.114
                                                      %#{computed ho1tgjnojkifeet2cwqrl10ji-15}.119)
                                                  "setHash mismatch")
                                                (call
                                                  %record.83
                                                  (call
                                                    %keyOf.79
                                                    #vu8(112 114 101 100
                                                         114 58 97 116 116
                                                         101 115 116 58 110
                                                         97 116 58 0 0 0 0
                                                         0 0 0 0 0 0 0 0 0
                                                         0 0)
                                                    %rootHash.113
                                                    %setHash.114))))))))))
        (tuple)))
 (circuit
   %isAttested.10
   ((%key.120 (tbytes 32)))
   (tboolean)
   (public-ledger %attestations.9 (3) member %key.120))
 (circuit
   %pause.14
   ()
   (ttuple)
   (seq (call %assertOnlyOwner.52) (call %_pause.68) (tuple)))
 (circuit
   %unpause.16
   ()
   (ttuple)
   (seq (call %assertOnlyOwner.52)
        (call %_unpause.69)
        (tuple)))
 (circuit
   %transferOwnership.15
   ((%newOwner.121
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tstruct ContractAddress (bytes (tbytes 32)))))))
   (ttuple)
   (seq (call %transferOwnership.47 %newOwner.121) (tuple)))
 (circuit
   %owner.13
   ()
   (tstruct
     Either
     (is_left (tboolean))
     (left (tbytes 32))
     (right (tstruct ContractAddress (bytes (tbytes 32)))))
   (call %owner.46))
 (circuit %isPaused.11 () (tboolean) (call %isPaused.65)))
