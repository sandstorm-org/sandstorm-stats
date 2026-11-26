-- One saved outbound capability; never expose it through the HTTP API.
CREATE TABLE marketplace (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    cap TEXT NOT NULL,
    updated_at INTEGER NOT NULL DEFAULT 0,
    names TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(names) AND json_type(names) = 'object')
) STRICT;
