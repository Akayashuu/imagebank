# Importing generation folders

`imagebank import <dir> --project <p>` reads a tree of generation batches
and copies every image into the bank. The source tree is only read.

```text
<dir>/
├── 2026-11-21-octopus-pet/      one batch = one collection
│   ├── manifest.json            optional
│   └── sources/concepts/casino_a.png
└── 2026-11-23-christmas-gifts/
    └── …
```

Every direct sub-directory of `<dir>` that holds at least one image becomes
a collection named after it. If `<dir>` itself holds a `manifest.json`, it
is imported as a single batch instead, and so is a `<dir>` that holds images
but no sub-directory with images. Images are found at any depth inside a
batch. The collection name is the folder name normalized to a slug.

## Naming entries

An entry is named after its file stem (`casino_a` for
`sources/concepts/casino_a.png`). When two images of one batch share a
stem, both are named after their path inside the batch without its
extension, `/` written as `:` (`sources:anim:north:frame_0`). When two
images still share that name, which happens for `casino.png` and
`casino.jpg` in one folder, both get their extension after a colon
(`casino:png`, `casino:jpg`). If a name is still taken, the later image gets
a counter (`casino:jpg:2`). Images are visited in sorted path order, so the
names are the same on every run. No image is dropped for its name. The
entry's `source_path` is the absolute path of the file it was read from.

## Linking an image to its job

A manifest is free-form JSON: the importer does not require a schema. For
each image, at its path relative to the batch, it looks at every JSON object
inside the manifest and keeps the best match, the highest rank first:

1. **path**: a string field of the object (or a string in one of its
   arrays) is that relative path, or ends with `/<relative path>`;
2. **file name**: a string field is the file name, or a path ending the
   relative path, such as `north/frame_0.png`;
3. **folder**: a string field is a folder that contains the image, the
   longest such folder winning (animation frames under one job);
4. **name**: the object's `name` equals the file stem, and only when no
   string field of the object matches the image.

Between two objects of the same rank, the longer matching string wins.

A string with more than 32 `/` separators is not used by steps 1 and 2: the
importer would otherwise index every one of its suffixes. Such a string is
listed in `failures` with the job it belongs to, and the images it would have
matched fall back to step 3.

Jobs are read at most 16 levels deep, counting objects and arrays from the
top of the manifest. An object nested deeper is not a job and is never matched;
it is listed in `failures` with its JSON pointer, and the images it would have
matched fall back to the other objects. Each job keeps only its own key or
position and a link to its parent, so the memory held for the jobs grows with
the manifest, not with its depth times its key lengths.

From the matched job it fills the generation columns with the first field
present among:

| Column | Fields |
|---|---|
| `prompt` | `description`, `prompt`, `action` |
| `negative` | `negative`, `negative_description` |
| `seed` | `seed` |
| `size` | `size`, `image_size`, `output_size` |
| `model` | `model`, `model_name`, then the batch's `api.model_name`, `model` |

The whole job object goes into `options`. The collection's `metadata` is the
manifest's top-level keys, minus each top-level array that holds a JSON
object (the job lists). An object that contains a job list, such as
`api: {jobs: [...]}`, stays in `metadata`. `purpose` or `subject` becomes its
`purpose`. The generator is `--generator`, default `pixellab`.

An image with no match is imported without a generation record.

## Secrets

A key named `secret`, `token`, `password`, `passwd`, `api_key`, `apikey`,
`authorization`, `cookie`, `private_key`, `access_key`, `secret_key`,
`client_secret`, `access_token`, `refresh_token`, `auth_token`,
`bearer_token`, `id_token`, `session_token` or `api_token`, or ending with
`_secret`, `_password`, `_api_key`, `_private_key` or `_access_key`, anywhere
in a manifest is dropped, at any depth, before anything is stored. A key
ending with `_token` is also dropped when its value is a JSON string, so
`github_token: "ghp_..."` is dropped. The same key is kept when its value is a
number, a boolean, `null`, an array or an object, so `prompt_token: 5`,
`max_tokens: 256` and `tokens_used: 3` reach the metadata. The exact names
above are dropped whatever their value. The match ignores letter case and reads
`-` as `_`, so `API-Key` is dropped too. The report lists each dropped key
once under `dropped_secrets`.

## Failures that stop one thing only

A `manifest.json` that cannot be read, is not valid JSON or is not a JSON
object is listed in `failures` with its path and the reason. That batch is
skipped whole: its images are not imported and its collection is not
described. Fix the manifest and import again.

A batch folder whose name normalizes to nothing (`!!!`) is listed in
`failures` with its path and left out; the other batches go on.

An image sitting directly in `<dir>` while its sub-folders hold batches is
listed in `failures` and left out: move it into a batch folder.

An image whose name is longer than 200 characters, holds a character a
name cannot hold, or is not valid UTF-8 is listed in `failures` and left
out; the rest of its batch goes on. A batch folder whose name is not valid
UTF-8 is listed in `failures` the same way.

The import root path itself is resolved, because the caller named it, so a
link given as the root is followed. Every symbolic link found under the root,
to a file or to a folder, is never followed. Each one is listed in `failures`
with the reason "a link is not followed", and the rest of the import goes on. A batch folder that is a
link is listed and not imported, even when it points inside the root or
outside it. A batch whose `manifest.json` is a link is left out, and the link
is listed. Dry run lists them too.

## Chunks

Images are written in chunks of up to 256 images or 64 MiB. The byte cap is
checked after each file, so a chunk closes after the file that crosses 64 MiB
and may hold up to one file more (at most 32 MiB). A file that is not
a readable image is listed in `failures` and is in no chunk, so it never
stops a chunk. A chunk that fails to commit stops the import with that error;
the chunks before it stay, and importing again skips them.

A manifest must be a regular file of at most 16 MiB (16777216 bytes) holding
UTF-8 text. A pipe, a device or a larger file is refused with its path and the
reason, the importer never waits on it and never reads it whole.

## Report

The import answers with the number of collections seen, images added,
images linked to a job, images skipped, and `failures`: files with an image
extension whose bytes are not a readable image, listed with the reason and
left out without stopping the import.

## Idempotence

An image already present under the same name in the same collection is
skipped, so running the import again after a new batch only adds the new
images. `--dry-run` runs the same checks as a real import (manifest, secrets, image
validation) and reports the same counts and failures, but changes nothing.
