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
extension, `/` written as `:` (`sources:anim:north:frame_0`). The entry's
`source_path` is the absolute path of the file it was read from.

## Linking an image to its job

A manifest is free-form JSON: the importer does not require a schema. For
each image, at its path relative to the batch, it looks at every JSON object
inside the manifest and keeps the best match:

1. **exact**: a string field of the object (or a string in one of its
   arrays) is that relative path, or ends with `/<relative path>`;
2. **folder**: a string field is a folder that contains the image, the
   longest such folder winning (animation frames under one job);
3. **name**: the object's `name` equals the file stem.

From the matched job it fills the generation columns with the first field
present among:

| Column | Fields |
|---|---|
| `prompt` | `description`, `prompt`, `action` |
| `negative` | `negative`, `negative_description` |
| `seed` | `seed` |
| `size` | `size`, `image_size`, `output_size` |
| `model` | `model`, `model_name`, then the batch's `api.model_name`, `model` |

The whole job object goes into `options`. The manifest minus its arrays of
jobs becomes the collection's `metadata`, and `purpose` or `subject` its
`purpose`. The generator is `--generator`, default `pixellab`.

An image with no match is imported without a generation record.

## Secrets

A key named `secret`, `token`, `password`, `api_key`, `apikey` or
`authorization`, or ending with `_token`, `_secret` or `_password`, anywhere
in a manifest is dropped, at any depth, before anything is stored. The
report lists every dropped key under `dropped_secrets`.

## Report

The import answers with the number of collections seen, images added,
images linked to a job, images skipped, and `failures`: files with an image
extension whose bytes are not a readable image, listed with the reason and
left out without stopping the import.

## Idempotence

An image already present under the same name in the same collection is
skipped, so running the import again after a new batch only adds the new
images. `--dry-run` prints what would be added and changes nothing.
