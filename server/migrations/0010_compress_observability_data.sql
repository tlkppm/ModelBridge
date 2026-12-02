PRAGMA defer_foreign_keys = ON;

CREATE TABLE llm_call_requests_compressed (
    call_id TEXT PRIMARY KEY,
    headers_data BLOB NOT NULL,
    body_data BLOB NOT NULL,
    headers_encoding TEXT NOT NULL DEFAULT 'identity',
    body_encoding TEXT NOT NULL DEFAULT 'identity',
    byte_count INTEGER NOT NULL,
    FOREIGN KEY(call_id) REFERENCES llm_calls(call_id) ON DELETE CASCADE
);

INSERT INTO llm_call_requests_compressed(call_id, headers_data, body_data, headers_encoding, body_encoding, byte_count)
SELECT call_id, CAST(headers_json AS BLOB), CAST(body_json AS BLOB), 'identity', 'identity', byte_count
FROM llm_call_requests;

DROP TABLE llm_call_requests;
ALTER TABLE llm_call_requests_compressed RENAME TO llm_call_requests;

ALTER TABLE llm_call_response_chunks ADD COLUMN encoding TEXT NOT NULL DEFAULT 'identity';
ALTER TABLE blobs ADD COLUMN encoding TEXT NOT NULL DEFAULT 'identity';
