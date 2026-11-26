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

## Links are never followed

Symbolic links are never followed, anywhere in the tree. A symlinked batch
folder, a symlinked image, a symlinked `manifest.json` and a symlink inside a
batch are each listed in `failures` with their path relative to `<dir>` and
the reason, and nothing behind them is read. The manifest is opened without
following a link, and only a regular file is read, so a named pipe or a
device cannot block the import. The root folder itself is canonicalized
because it is the path the operator typed; nothing inside it is resolved.

## Naming entries

An entry is named after its file stem (`casino_a` for
`sources/concepts/casino_a.png`). When two images of one batch share a
stem, both are named after their path inside the batch without its
extension, `/` written as `:` (`sources:anim:north:frame_0`). The entry's
`source_path` is the path of the file relative to the folder that was
imported, for example `2026-11-21-octopus-pet/sources/concepts/casino_a.png`.
It never contains the machine's absolute path.

An image whose name would contain a Unicode format character (zero-width
spaces, bidirectional marks and overrides, the invisible operators,
byte-order marks, language tags and similar characters of the general
category `Cf`) is refused: it would look like another name and could hide
text from a reader. It is listed in `failures` and left out. The one
exception is a zero-width joiner (U+200D) or non-joiner (U+200C) whose two
neighbours are both non-ASCII letters, marks, emoji or symbols, as in
`family-👨‍👩‍👧` or Persian words written with a non-joiner. A joiner next to an
ASCII character is refused, so `pay` + U+200D + `pal` cannot pass for `paypal`;
at an edge of the name or next to a space, a control or any other format
character, it is refused too.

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

Nothing secret is stored, in the metadata or in a generation's `options`.
A key is folded before it is compared: letters are lowercased and every
separator (`_`, `-`, spaces, camelCase boundaries) is removed, so
`clientSecret`, `client-secret`, `CLIENT_SECRET` and `clientsecret` are the
same key, and so are `dbPassword` and `dbpassword`.

A digit does not hide a secret word. A key is also checked without its digits
and with the common leet digits read as letters (`0` as `o`, `1` as `i` or
`l`, `3` as `e`, `4` as `a`, `5` as `s`, `7` as `t`), so `api2key`, `tok3n`,
`p4ssword` and `pa55word` are dropped like `apikey`, `token` and `password`.

A folded key is dropped, at any depth, with its value, whatever the value is,
when it is one of the exact names `secret`, `token`, `password`, `passwd`,
`apikey`, `privatekey`, `accesskey`, `secretkey`, `clientsecret`,
`accesstoken`, `refreshtoken`, `authtoken`, `bearertoken`, `idtoken`,
`sessiontoken`, `apitoken`, `authorization` or `cookie`, or when it contains
one of the stems `password`, `passwd`, `passphrase`, `secret`, `credential`,
`apikey`, `privatekey`, `signingkey`, `accesskey` or `cookie`, or the stem
`auth` (except inside `author` and `authority`). A key named `pwd` is dropped
too; `pwd` is only matched as a whole key, so `pwdx` is not a secret stem.

A key that contains `token` or `session` (`githubtoken`, `tokenvalue`,
`sessionid`) is dropped when its value holds text: a string, or an array with a
string in it. The same key is kept when its value is a number, a boolean or
`null`, so `prompt_token: 5` and `max_tokens: 256` reach the metadata. A few
counter keys skip the key rule: `tokens`, `max_tokens`, `tokens_used`,
`tokens_count`, `prompt_token(s)`, `stop_token`, `cache_token`,
`sampling_token`. Their value must be a number or a numeric string; any other
value, including an opaque string such as `Zq8LmPw7RtYv9BnKx3Hd`, is dropped
as unexpected. Their string values still go through the credential shapes
below.

Every string value is also scanned for credential shapes, whatever its key.
A match is redacted and the key is recorded as holding a credential:

- an `Authorization:` header of any scheme (`Basic`, `Digest`, `Token`,
  `Negotiate`, `AWS4-HMAC-SHA256`, in any case) keeps the word `Authorization`
  and loses the rest of its value, when the first token after the scheme has
  at least 8 characters;
- a bearer token keeps its word and loses its value: an `Authorization:
  Bearer` header always; a bare `Bearer` followed by one space-free value of
  at least 16 characters is redacted whole, even without a digit
  (`Bearer LEAK-NODIGITabcdefghijk`); a bare `Bearer` followed by a value of at
  least nine characters that holds a digit is redacted too. Prose such as
  "a bearer carrying a sword" is left alone;
- a whole string value that is an opaque token is replaced, whatever its key:
  a hex digest of 32 or more characters, or a base64 or base64url blob of 24 or
  more characters with no space, a lowercase letter, an uppercase letter and a
  digit (`9f86d081...`, `wJalrXUtnFEMI/K7MDENG/...`). The counter keys listed
  above are exempt, so their numeric strings are kept. Accepted consequence: a
  manifest field holding a sha256 hex digest, or an all-digit identifier of 32
  characters or more, is redacted under any other key, and an opaque value of
  fewer than 24 characters such as `Zq8LmPw7RtYv9BnKx3Hd` is kept;
- the user and password of a URL (`https://user:pass@host`) are removed and
  the URL is kept;
- a `NAME=value` or `name: value` pair whose name holds a secret word and
  whose value is a single token of at least 16 characters with no space
  (`OPENAI_API_KEY=sk-...`) keeps the name and loses the value. A shorter
  value after a secret word is redacted by the next bullet, whatever its
  length; prose such as "a token: a gold coin" is left alone;
- a secret word (`password`, `token`, `secret`, `passwd`, `passphrase`,
  `credential`, `authorization`, `api_key`, `private_key`, `access_key`)
  followed by `:` or `=` and one token with no space, which ends the value or
  is followed by `,`, `;`, a newline or a quote, loses that token whatever its
  length: `password: hunter2` and `db password: LEAK-HUNTER` keep their word
  and lose the value. A token followed by more words is prose, so
  "a token: a gold coin on a table" is left intact;
- a token with a well-known prefix (`ghp_`, `gho_`, `github_pat_`, `glpat-`,
  `xox?-`, `hf_`, `sk-`, `AKIA`, `AIza`) is replaced;
- a JSON Web Token (three base64url parts, the first two starting `eyJ`) is
  replaced;
- a Stripe-style key (`sk_live_`, `sk_test_`, `pk_live_`, `pk_test_`,
  `rk_live_`, `rk_test_`) is replaced;
- a `Cookie:` header keeps its word and loses its `name=value` pairs.

Ordinary prose and counts are not touched: `task-manager`, `max_tokens=256`,
`a red fox`, "my db password is hunter2" and "a token: a gold coin" stay as
they are. Only structured shapes are redacted, never a word in a sentence.

The same rules apply to the job object that fills `options`, to the prompt,
the negative prompt, the model and the purpose. A prompt that held a
credential keeps its other words and is recorded as `prompt` in
`dropped_secrets`. The report lists each key once under `dropped_secrets`,
whether it was dropped or redacted.

## Failures that stop one thing only

A `manifest.json` that cannot be read, is not valid JSON or is not a JSON
object is listed in `failures` with its path and the reason. That batch is
skipped whole: its images are not imported and its collection is not
described. Fix the manifest and import again. A manifest that is a symbolic
link, a named pipe, a device or any other non-regular file counts as unreadable
under the same rule: exactly one failure names the manifest, and nothing is
added from that batch.

An image whose name is longer than 200 characters, holds a character a
name cannot hold, or holds a Unicode format character, is listed in
`failures` and left out; the rest of its batch goes on.

An image whose header declares more than 16384 pixels on a side, or more
than 64 Mpx in all, is refused with `unsupported_image` before its pixels
are ever decoded, and is listed in `failures` the same way.

## Report

The import answers with the number of collections seen, images added,
images linked to a job, images skipped, and `failures`: files with an image
extension whose bytes are not a readable image, listed with the reason and
left out without stopping the import.

## Idempotence

An image already present under the same name in the same collection is
skipped, so running the import again after a new batch only adds the new
images. `--dry-run` prints what would be added and changes nothing.
