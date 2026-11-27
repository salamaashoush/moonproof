// Simulator and network tests for the counter contract.
//
// Run via `moonproof test` (or `moonproof test --coverage` for circuit coverage).
// Switch chains without editing tests via `moonproof test --chain localdev --wallet dev`.

import XCTest
import Moonproof

final class CounterTests: XCTestCase {
    func testStartsAtZero() async throws {
        let chain = try await chainFromEnv()
        let counter = try await chain.deploy("counter")
        let round = try await counter.readInt64("round")
        XCTAssertEqual(round, 0)
    }

    func testIncrementAdvancesRound() async throws {
        let chain = try await chainFromEnv()
        let counter = try await chain.deploy("counter")
        _ = try await counter.call("increment")
        _ = try await counter.call("increment")
        let round = try await counter.readInt64("round")
        XCTAssertEqual(round, 2)
    }

    func testAnyoneMayIncrement() async throws {
        let chain = try await chainFromEnv()
        let counter = try await chain.deploy("counter")
        _ = try await counter.asAccount(name: "bob").call("increment")
        let round = try await counter.readInt64("round")
        XCTAssertEqual(round, 1)
    }

    func testSnapshotAndRevert() async throws {
        let chain = try simulator()
        let counter = try await chain.deploy("counter")
        try await chain.withSnapshot {
            _ = try await counter.call("increment")
            let mid = try await counter.readInt64("round")
            XCTAssertEqual(mid, 1)
        }
        let after = try await counter.readInt64("round")
        XCTAssertEqual(after, 0)
    }
}
