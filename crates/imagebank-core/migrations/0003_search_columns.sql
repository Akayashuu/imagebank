ALTER TABLE entry ADD COLUMN name_casefold TEXT NOT NULL DEFAULT '';
ALTER TABLE generation ADD COLUMN prompt_casefold TEXT;
ALTER TABLE generation ADD COLUMN negative_casefold TEXT;
ALTER TABLE annotation ADD COLUMN note_casefold TEXT NOT NULL DEFAULT '';
UPDATE entry SET name_casefold = casefold(name);
UPDATE generation SET prompt_casefold = casefold(prompt), negative_casefold = casefold(negative)
WHERE prompt IS NOT NULL OR negative IS NOT NULL;
UPDATE annotation SET note_casefold = casefold(note);
