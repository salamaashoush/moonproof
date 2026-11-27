// Smoke test for the Moonproof C# binding.
//
// Mirrors the Python / Kotlin / Swift / Go smoke tests — every UDL
// surface exercised once, plus the SigningProvider callback. Run via
// `tests/bindings/dotnet/run.sh`.
//
// We compile the test in the same assembly as the generated
// `moonproof.cs` so that types declared `internal` (the bindgen
// default) are visible without a uniffi.toml `--public` override.

using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using uniffi.moonproof;

namespace moonproof.tests;

internal static class SmokeTest {
    private static int failures = 0;

    private static void Check(string name, bool ok, string detail = "") {
        if (ok) {
            Console.WriteLine($"ok    {name}");
        } else {
            Console.WriteLine($"FAIL  {name}{(detail.Length > 0 ? $" — {detail}" : "")}");
            failures += 1;
        }
    }

    private sealed class CountingProvider : SigningProvider {
        public int Calls;
        private readonly object _lock = new();

        public byte[] Sign(SecretBytes payload) {
            lock (_lock) Calls += 1;
            var bytes = payload.Expose();
            Array.Reverse(bytes);
            return bytes;
        }
    }

    private sealed class RefusingProvider : SigningProvider {
        public byte[] Sign(SecretBytes payload) =>
            throw new SigningException.Refused("user said no");
    }

    public static async Task<int> Main(string[] args) {
        var version = MoonproofMethods.MoonproofVersion();
        Check("MoonproofVersion non-empty", version.Length > 0, $"got: '{version}'");
        Check("MoonproofVersion contains digit", version.Any(char.IsDigit), $"got: '{version}'");

        Check("ProofVersions contains V2", MoonproofMethods.ProofVersions().Contains("V2"));

        var sb = SecretBytes.FromPlaintext(System.Text.Encoding.UTF8.GetBytes("hello secret"));
        Check("SecretBytes.Len", sb.Len() == 12);
        Check("SecretBytes.IsEmpty=false", !sb.IsEmpty());
        Check("SecretBytes.Expose", System.Text.Encoding.UTF8.GetString(sb.Expose()) == "hello secret");

        try {
            using var prover = new Prover();
            try {
                prover.CircuitK("not valid json");
                Check("CircuitK rejects garbage", false, "expected throw");
            } catch (ProverException.ZkirParse) {
                Check("CircuitK throws ZkirParse", true);
            }
        } catch (Exception e) {
            Check("Prover ctor", false, e.ToString());
        }

        try {
            var p = new CountingProvider();
            var payloads = new[] {
                System.Text.Encoding.UTF8.GetBytes("alpha"),
                System.Text.Encoding.UTF8.GetBytes("bravo"),
                System.Text.Encoding.UTF8.GetBytes("charlie"),
            };
            var signatures = await MoonproofMethods.SignPayloads(p, payloads);
            Check("SignPayloads returns 3 sigs", signatures.Length == 3);
            Check("first reverses 'alpha'", System.Text.Encoding.UTF8.GetString(signatures[0]) == "ahpla");
            Check("CountingProvider observed 3 calls", p.Calls == 3);
        } catch (Exception e) {
            Check("SignPayloads happy path", false, e.ToString());
        }

        try {
            await MoonproofMethods.SignPayloads(new RefusingProvider(), new[] { System.Text.Encoding.UTF8.GetBytes("x") });
            Check("Refusing provider throws", false, "expected exception");
        } catch (SigningException.Refused) {
            Check("Refusing provider throws SigningException.Refused", true);
        }

        try {
            var fixture = Environment.GetEnvironmentVariable("MOONPROOF_COUNTER_IR_FIXTURE")
                ?? "crates/runtime-ir/tests/fixtures/counter.cbor";
            var ir = File.ReadAllBytes(fixture);
            using var artifact = MoonproofMethods.ArtifactFromBytes("counter", ir, new Dictionary<string, byte[]>());
            Check("testkit Artifact.Name", artifact.Name() == "counter");
            Check("testkit NightToken", MoonproofMethods.NightToken() == new string('0', 64));

            using var chain = MoonproofMethods.Simulator();
            Check("testkit Chain.Kind", chain.Kind() == "simulator");

            using var counter = chain.DeployArtifact(artifact);
            Check("testkit initial round == 0", counter.Read("round") is RuntimeValue.Int { Value: "0" });

            using var receipt = counter.Tx("increment", Array.Empty<RuntimeValue>());
            Check("testkit receipt txHash null", receipt.TxHash() == null);
            Check("testkit round == 1", counter.Read("round") is RuntimeValue.Int { Value: "1" });

            var snap = chain.Snapshot();
            using var bob = counter.AsAccount("bob");
            bob.Call("increment", Array.Empty<RuntimeValue>());
            Check("testkit bob round == 2", counter.Read("round") is RuntimeValue.Int { Value: "2" });

            chain.Revert(snap);
            Check("testkit revert round == 1", counter.Read("round") is RuntimeValue.Int { Value: "1" });

            var batch = chain.BeginBatch();
            using var _br = counter.CallInBatch(batch, "increment", Array.Empty<RuntimeValue>());
            chain.CommitBatch(batch);
            Check("testkit batch round == 2", counter.Read("round") is RuntimeValue.Int { Value: "2" });

            var alice = chain.HolderForAccount("alice");
            chain.Fund(alice, "500", null);
            Check("testkit alice balance == 500", chain.Balance(alice, null) == "500");

            var t0 = chain.Now();
            chain.Advance(60);
            Check("testkit clock advanced", chain.Now() == t0 + 60);
        } catch (Exception e) {
            Check("testkit simulator lifecycle", false, e.ToString());
        }

        Console.WriteLine();
        if (failures == 0) {
            Console.WriteLine("ALL TESTS PASSED");
            return 0;
        } else {
            Console.WriteLine($"{failures} TEST(S) FAILED");
            return 1;
        }
    }
}
