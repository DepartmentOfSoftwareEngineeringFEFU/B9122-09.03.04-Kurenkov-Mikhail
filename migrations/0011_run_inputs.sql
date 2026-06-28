CREATE TABLE run_inputs (
    run_id     INTEGER NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    version_id INTEGER NOT NULL REFERENCES artifact_versions(id) ON DELETE CASCADE,
    PRIMARY KEY (run_id, version_id)
);
