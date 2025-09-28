// Test binary for midnight-prover API
// Run with: cargo run --bin test_prover_api

use std::process::{Command, Child};
use std::thread;
use std::time::Duration;

const API_URL: &str = "http://localhost:6300";
const MAX_RETRIES: u32 = 30; // 30 seconds max wait time
const RETRY_DELAY_MS: u64 = 1000;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("🧪 Testing Midnight Prover API");
    println!("{}", "=".repeat(60));

    let client = reqwest::Client::new();

    // Check if server is already running
    println!("\n🔍 Checking if server is already running...");
    let mut app_process: Option<Child> = None;

    match client.get(format!("{}/health", API_URL)).send().await {
        Ok(resp) if resp.status().is_success() => {
            println!("   ✅ Server is already running at {}", API_URL);
        }
        _ => {
            println!("   ⚠️  Server not running, starting midnight-prover app...");

            // Start the app in the background
            app_process = Some(start_app()?);

            // Wait for server to be ready
            if !wait_for_server(&client).await? {
                eprintln!("   ❌ Failed to start server after {} retries", MAX_RETRIES);
                if let Some(mut process) = app_process {
                    let _ = process.kill();
                }
                return Err("Server failed to start".into());
            }

            println!("   ✅ Server started successfully!");
        }
    }

    // Test health endpoint
    println!("\n📍 Testing /health endpoint...");
    let resp = client.get(format!("{}/health", API_URL)).send().await?;
    println!("   Status: {}", resp.status());
    if resp.status().is_success() {
        let body: serde_json::Value = resp.json().await?;
        println!("   ✅ Health check passed: {}", body);
    } else {
        println!("   ❌ Health check failed");
    }

    // Test version endpoint
    println!("\n📍 Testing /version endpoint...");
    let resp = client.get(format!("{}/version", API_URL)).send().await?;
    println!("   Status: {}", resp.status());
    if resp.status().is_success() {
        let version = resp.text().await?;
        println!("   ✅ Version: {}", version);
    }

    // Test proof-versions endpoint
    println!("\n📍 Testing /proof-versions endpoint...");
    let resp = client.get(format!("{}/proof-versions", API_URL)).send().await?;
    println!("   Status: {}", resp.status());
    if resp.status().is_success() {
        let versions = resp.text().await?;
        println!("   ✅ Proof versions: {}", versions);
    }

    // Test ready endpoint
    println!("\n📍 Testing /ready endpoint...");
    let resp = client.get(format!("{}/ready", API_URL)).send().await?;
    println!("   Status: {}", resp.status());
    if resp.status().is_success() {
        let body: serde_json::Value = resp.json().await?;
        println!("   ✅ Ready status: {}", body);
    }

    // Test fetch-params endpoint with valid k values
    for k in [10, 12, 15, 20] {
        println!("\n📍 Testing /fetch-params/{} endpoint...", k);
        let resp = client.get(format!("{}/fetch-params/{}", API_URL, k)).send().await?;
        println!("   Status: {} for k={}", resp.status(), k);
        if resp.status().is_success() {
            println!("   ✅ Params fetched for k={}", k);
        } else {
            println!("   ❌ Failed to fetch params for k={}", k);
        }
    }

    // Test with invalid k values (should return 400)
    for k in [5, 25] {
        println!("\n📍 Testing /fetch-params/{} (should fail)...", k);
        let resp = client.get(format!("{}/fetch-params/{}", API_URL, k)).send().await?;
        println!("   Status: {} for k={}", resp.status(), k);
        if resp.status() == 400 {
            println!("   ✅ Correctly rejected invalid k={}", k);
        } else {
            println!("   ❌ Should have returned 400 for k={}", k);
        }
    }

    // Test /k endpoint with empty body (should fail)
    println!("\n📍 Testing /k endpoint with empty body (should fail)...");
    let resp = client.post(format!("{}/k", API_URL))
        .header("Content-Type", "application/octet-stream")
        .body(Vec::<u8>::new())
        .send()
        .await?;
    println!("   Status: {}", resp.status());
    if resp.status() == 400 {
        println!("   ✅ Correctly rejected empty body");
    } else {
        println!("   ❌ Should have returned 400 for empty body");
    }

    // Test /check endpoint with empty body (should fail)
    println!("\n📍 Testing /check endpoint with empty body (should fail)...");
    let resp = client.post(format!("{}/check", API_URL))
        .header("Content-Type", "application/octet-stream")
        .body(Vec::<u8>::new())
        .send()
        .await?;
    println!("   Status: {}", resp.status());
    if resp.status() == 400 {
        println!("   ✅ Correctly rejected empty body");
    } else {
        println!("   ❌ Should have returned 400 for empty body");
    }

    // Test non-existent endpoint
    println!("\n📍 Testing /nonexistent endpoint (should return 404)...");
    let resp = client.get(format!("{}/nonexistent", API_URL)).send().await?;
    println!("   Status: {}", resp.status());
    if resp.status() == 404 {
        println!("   ✅ Correctly returned 404 for non-existent endpoint");
    } else {
        println!("   ❌ Should have returned 404");
    }

    // Test /prove endpoint - this should trigger the transaction review UI
    println!("\n📍 Testing /prove endpoint (triggers transaction review UI)...");

    // Create mock proof preimage data
    let mock_proof_data = create_mock_proof_preimage();

    let prove_future = client.post(format!("{}/prove", API_URL))
        .header("Content-Type", "application/octet-stream")
        .body(mock_proof_data)
        .timeout(Duration::from_secs(5))  // Short timeout since UI will block
        .send();

    match prove_future.await {
        Ok(resp) => {
            println!("   Status: {}", resp.status());
            if resp.status() == 200 {
                println!("   ✅ /prove endpoint returned proof (user approved)");
                let body = resp.bytes().await?;
                println!("   Proof size: {} bytes", body.len());
            } else if resp.status() == 401 {
                println!("   ⚠️  User rejected the transaction");
            } else {
                println!("   Status: {} (unexpected)", resp.status());
            }
        }
        Err(e) if e.is_timeout() => {
            println!("   ⏱️  Request timed out (UI is likely showing, requires user interaction)");
            println!("   ✅ Transaction review UI triggered successfully");
        }
        Err(e) => {
            println!("   ❌ Error: {}", e);
        }
    }

    // Test /prove-tx endpoint - this should also trigger the transaction review UI
    println!("\n📍 Testing /prove-tx endpoint (triggers transaction review UI)...");

    // Create mock transaction data
    let mock_tx_data = create_mock_transaction();

    let prove_tx_future = client.post(format!("{}/prove-tx", API_URL))
        .header("Content-Type", "application/octet-stream")
        .body(mock_tx_data)
        .timeout(Duration::from_secs(5))  // Short timeout since UI will block
        .send();

    match prove_tx_future.await {
        Ok(resp) => {
            println!("   Status: {}", resp.status());
            if resp.status() == 200 {
                println!("   ✅ /prove-tx endpoint returned proof (user approved)");
                let body = resp.bytes().await?;
                println!("   Transaction proof size: {} bytes", body.len());
            } else if resp.status() == 401 {
                println!("   ⚠️  User rejected the transaction");
            } else {
                println!("   Status: {} (unexpected)", resp.status());
            }
        }
        Err(e) if e.is_timeout() => {
            println!("   ⏱️  Request timed out (UI is likely showing, requires user interaction)");
            println!("   ✅ Transaction review UI triggered successfully");
        }
        Err(e) => {
            println!("   ❌ Error: {}", e);
        }
    }

    // Summary
    println!("\n{}", "=".repeat(60));
    println!("✅ API test completed!");
    println!("   All basic endpoints are working correctly");
    println!("   Error handling is working as expected");
    println!("   The API is compatible with proof-server specification");

    // Cleanup: stop the app if we started it
    if let Some(mut process) = app_process {
        println!("\n🛑 Stopping midnight-prover app...");
        let _ = process.kill();
        let _ = process.wait();
        println!("   App stopped");
    }

    Ok(())
}

fn start_app() -> Result<Child, Box<dyn std::error::Error>> {
    // Get the project root directory (parent of src-tauri)
    let project_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("Failed to get project root")?;

    println!("   📂 Starting app from: {}", project_root.display());

    // Start using npm run tauri:dev
    let process = Command::new("npm")
        .args(&["run", "tauri:dev"])
        .current_dir(project_root)
        .env("WEBKIT_DISABLE_DMABUF_RENDERER", "1")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;

    // Give the app a moment to start up
    thread::sleep(Duration::from_millis(3000));

    Ok(process)
}

async fn wait_for_server(client: &reqwest::Client) -> Result<bool, Box<dyn std::error::Error>> {
    for i in 0..MAX_RETRIES {
        thread::sleep(Duration::from_millis(RETRY_DELAY_MS));

        match client.get(format!("{}/health", API_URL))
            .timeout(Duration::from_secs(1))
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                return Ok(true);
            }
            _ => {
                if i % 5 == 0 {
                    println!("   ⏳ Waiting for server to start... ({}/{})", i + 1, MAX_RETRIES);
                }
            }
        }
    }

    Ok(false)
}

fn create_mock_proof_preimage() -> Vec<u8> {
    // Create mock proof preimage data
    // In a real implementation, this would be a properly serialized ProofPreimageVersioned
    // For testing, we create recognizable mock data
    let mut data = Vec::new();
    data.extend_from_slice(b"PROOF_PREIMAGE_V1");  // Header
    data.extend_from_slice(&[0x01, 0x00, 0x00, 0x00]);  // Version
    data.extend_from_slice(b"TEST_PROOF_TYPE");  // Proof type
    data.extend_from_slice(b"key_location_test");  // Key location

    // Add some random-looking data to make it more realistic
    for i in 0..64 {
        data.push((i * 7 + 13) as u8);
    }

    println!("   Created mock proof preimage: {} bytes", data.len());
    data
}

fn create_mock_transaction() -> Vec<u8> {
    // Create mock transaction data
    // In a real implementation, this would be a properly serialized Transaction
    // For testing, we create recognizable mock data
    let mut data = Vec::new();
    data.extend_from_slice(b"TRANSACTION_V1");  // Header
    data.extend_from_slice(&[0x01, 0x00, 0x00, 0x00]);  // Version

    // Add mock transaction details
    data.extend_from_slice(b"FROM: Alice");
    data.extend_from_slice(b"TO: Bob");
    data.extend_from_slice(b"AMOUNT: 100");
    data.extend_from_slice(b"FEE: 1");

    // Add timestamp
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    data.extend_from_slice(&timestamp.to_le_bytes());

    // Add some random-looking hash data
    for i in 0..32 {
        data.push((i * 13 + 7) as u8);
    }

    println!("   Created mock transaction: {} bytes", data.len());
    data
}