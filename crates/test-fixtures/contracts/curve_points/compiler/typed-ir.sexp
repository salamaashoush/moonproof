(program
  (type-descriptors (%descriptor.88 (tpoint (curve-jubjub)))
    (%descriptor.89 (tpoint (curve-secp256k1)))
    (%descriptor.90
      (tstruct
        WeierstrassKeys
        (jubjub (tpoint (curve-jubjub)))
        (k1 (tpoint (curve-secp256k1)))))
    (%descriptor.91 (tpoint (curve-curve25519)))
    (%descriptor.92 (tfield (field-scalar (curve-curve25519))))
    (%descriptor.93
      (tstruct
        Ed25519Signature
        (r (tpoint (curve-curve25519)))
        (s (tfield (field-scalar (curve-curve25519))))))
    (%descriptor.94 (tpoint (curve-secp256r1)))
    (%descriptor.95 (tunsigned 18446744073709551615))
    (%descriptor.96 (tboolean)) (%descriptor.97 (tbytes 32))
    (%descriptor.98
      (tstruct
        Either
        (is_left (tboolean))
        (left (tbytes 32))
        (right (tbytes 32))))
    (%descriptor.99
      (tunsigned 340282366920938463463374607431768211455))
    (%descriptor.100
      (tstruct ContractAddress (bytes (tbytes 32))))
    (%descriptor.101 (tstruct UserAddress (bytes (tbytes 32))))
    (%descriptor.102
      (tstruct
        Either
        (is_left (tboolean))
        (left (tstruct ContractAddress (bytes (tbytes 32))))
        (right (tstruct UserAddress (bytes (tbytes 32))))))
    (%descriptor.103
      (tstruct
        Maybe
        (is_some (tboolean))
        (value
          (tstruct
            Either
            (is_left (tboolean))
            (left (tstruct ContractAddress (bytes (tbytes 32))))
            (right (tstruct UserAddress (bytes (tbytes 32))))))))
    (%descriptor.104 (tunsigned 255))
    (%descriptor.105 (tunsigned 4294967295)))
  (kernel-declaration (%kernel.10 () (Kernel)))
  (public-ledger-declaration
    ((%jubjub.1 (0) (__compact_Cell (tpoint (curve-jubjub))))
      (%k1.2 (1) (__compact_Cell (tpoint (curve-secp256k1))))
      (%r1.3 (2) (__compact_Cell (tpoint (curve-secp256r1))))
      (%ed.0 (3) (__compact_Cell (tpoint (curve-curve25519)))))
    (constructor () (tuple)))
  (export-typedef
    WeierstrassKeys
    ()
    (tstruct
      WeierstrassKeys
      (jubjub (tpoint (curve-jubjub)))
      (k1 (tpoint (curve-secp256k1)))))
  (circuit
    %swapJubjub.7
    ((%p.11 (tpoint (curve-jubjub))))
    (tpoint (curve-jubjub))
    (seq (const
           (%#{old ldt072mb9e8huadso0ucudj0o-0}.12
             (tpoint (curve-jubjub)))
           (public-ledger %jubjub.1 (0) read))
         (seq (public-ledger %jubjub.1 (0) write %p.11)
              %#{old ldt072mb9e8huadso0ucudj0o-0}.12)))
  (circuit
    %swapK1.8
    ((%p.13 (tpoint (curve-secp256k1))))
    (tpoint (curve-secp256k1))
    (seq (const
           (%#{old ldt072mb9e8huadso0ucudj0o-1}.14
             (tpoint (curve-secp256k1)))
           (public-ledger %k1.2 (1) read))
         (seq (public-ledger %k1.2 (1) write %p.13)
              %#{old ldt072mb9e8huadso0ucudj0o-1}.14)))
  (circuit
    %swapR1.9
    ((%p.15 (tpoint (curve-secp256r1))))
    (tpoint (curve-secp256r1))
    (seq (const
           (%#{old ldt072mb9e8huadso0ucudj0o-2}.16
             (tpoint (curve-secp256r1)))
           (public-ledger %r1.3 (2) read))
         (seq (public-ledger %r1.3 (2) write %p.15)
              %#{old ldt072mb9e8huadso0ucudj0o-2}.16)))
  (circuit
    %swapEd.6
    ((%p.17 (tpoint (curve-curve25519))))
    (tpoint (curve-curve25519))
    (seq (const
           (%#{old ldt072mb9e8huadso0ucudj0o-3}.18
             (tpoint (curve-curve25519)))
           (public-ledger %ed.0 (3) read))
         (seq (public-ledger %ed.0 (3) write %p.17)
              %#{old ldt072mb9e8huadso0ucudj0o-3}.18)))
  (circuit
    %setEdFromSignature.4
    ((%sig.19
       (tstruct
         Ed25519Signature
         (r (tpoint (curve-curve25519)))
         (s (tfield (field-scalar (curve-curve25519)))))))
    (ttuple)
    (seq (seq (const
                (%tmp.21 (tpoint (curve-curve25519)))
                (elt-ref %sig.19 r 0))
              (public-ledger %ed.0 (3) write %tmp.21))
         (tuple)))
  (circuit
    %setWeierstrass.5
    ((%keys.20
       (tstruct
         WeierstrassKeys
         (jubjub (tpoint (curve-jubjub)))
         (k1 (tpoint (curve-secp256k1))))))
    (ttuple)
    (seq (seq (const
                (%tmp.22 (tpoint (curve-jubjub)))
                (elt-ref %keys.20 jubjub 0))
              (public-ledger %jubjub.1 (0) write %tmp.22))
         (seq (const
                (%tmp.23 (tpoint (curve-secp256k1)))
                (elt-ref %keys.20 k1 1))
              (public-ledger %k1.2 (1) write %tmp.23))
         (tuple))))
