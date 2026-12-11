# Contributor guidance

Use `npm test`, `npm run build`, and `cargo test --locked --manifest-path src-tauri/Cargo.toml` from the project root. Run native tests with fixture databases and simulated services. Keep queued edits recoverable through save failures, close requests, and synchronization. Preserve existing SQLite data and verify backup and restore compatibility before releasing a storage dependency update. Use a disposable Nextcloud account for any separately authorized server-writing checks.
