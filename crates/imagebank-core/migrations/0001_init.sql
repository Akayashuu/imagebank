CREATE TABLE project (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    description TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL
);

CREATE TABLE collection (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    purpose TEXT NOT NULL DEFAULT '',
    metadata TEXT NOT NULL DEFAULT '{}',
    created_at INTEGER NOT NULL,
    UNIQUE (project_id, name)
);

CREATE TABLE image (
    hash TEXT PRIMARY KEY,
    format TEXT NOT NULL,
    width INTEGER NOT NULL,
    height INTEGER NOT NULL,
    bytes INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE entry (
    id INTEGER PRIMARY KEY,
    collection_id INTEGER NOT NULL REFERENCES collection (id) ON DELETE CASCADE,
    image_hash TEXT NOT NULL REFERENCES image (hash),
    name TEXT NOT NULL,
    origin TEXT NOT NULL,
    source_path TEXT,
    created_at INTEGER NOT NULL,
    UNIQUE (collection_id, name)
);

CREATE INDEX entry_image ON entry (image_hash);

CREATE TABLE generation (
    entry_id INTEGER PRIMARY KEY REFERENCES entry (id) ON DELETE CASCADE,
    generator TEXT NOT NULL,
    model TEXT,
    prompt TEXT,
    negative TEXT,
    seed INTEGER,
    size INTEGER,
    options TEXT NOT NULL DEFAULT '{}'
);

CREATE INDEX generation_seed ON generation (seed);

CREATE TABLE annotation (
    entry_id INTEGER PRIMARY KEY REFERENCES entry (id) ON DELETE CASCADE,
    status TEXT NOT NULL,
    rating INTEGER NOT NULL,
    note TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL
);

CREATE TABLE tag (
    entry_id INTEGER NOT NULL REFERENCES entry (id) ON DELETE CASCADE,
    tag TEXT NOT NULL,
    PRIMARY KEY (entry_id, tag)
);

CREATE INDEX tag_tag ON tag (tag);

CREATE TABLE journal (
    id INTEGER PRIMARY KEY,
    entry_id INTEGER NOT NULL REFERENCES entry (id) ON DELETE CASCADE,
    at INTEGER NOT NULL,
    actor TEXT NOT NULL,
    field TEXT NOT NULL,
    before TEXT,
    after TEXT
);

CREATE INDEX journal_entry ON journal (entry_id);
