CREATE INDEX entry_collection_created ON entry (collection_id, created_at, id);

CREATE INDEX entry_created ON entry (created_at, id);

CREATE INDEX generation_generator ON generation (generator);
