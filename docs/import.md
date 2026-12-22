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
the reason, and nothing behind them is read. A batch whose `manifest.json` is
a link is skipped and not counted in `collections`, since nothing is imported
from it. The manifest is opened without
following a link, and only a regular file is read, so a named pipe or a
device cannot block the import. The root folder itself is canonicalized
because it is the path the operator typed; nothing inside it is resolved.

## Naming entries

An entry is named after its file stem (`casino_a` for
`sources/concepts/casino_a.png`). When two images of one batch share a
stem, both are named after their path inside the batch without its
extension, `/` written as `:` (`sources:anim:north:frame_0`). When two
images still share that name, which happens for `casino.png` and
`casino.jpg` in one folder, both get their extension after a colon
(`casino:png`, `casino:jpg`). If a name is still taken, the later image gets
a counter (`casino:jpg:2`). Images are visited in sorted path order, so the
names are the same on every run. An image is left out for its name only when
that name cannot be used, as described below. The entry's `source_path` is the
path of the file it was read from, relative to the imported folder (for example
`2026-11-21-pets/sources/casino_a.png`), so no absolute path of the machine is
stored.

An image whose name would contain a Unicode format character (zero-width
spaces, bidirectional marks and overrides, the invisible operators,
byte-order marks, language tags and similar characters of the general
category `Cf`) is refused: it would look like another name and could hide
text from a reader. It is listed in `failures` and left out. The one
exception is a zero-width joiner (U+200D) or non-joiner (U+200C) whose two
neighbours are both non-ASCII letters, marks, emoji or symbols of the same
script, as in `family-👨‍👩‍👧` or Persian words written with a non-joiner. A
joiner next to an ASCII character, or between two characters of different
scripts, is refused, so `pay` + U+200D + `pal` cannot pass for `paypal`; at an
edge of the name or next to a space, a control or any other format character,
it is refused too.

A name must satisfy the Highly Restrictive level of Unicode Technical Standard
#39 (restriction level detection, as implemented by the `unicode-security`
crate). Only the letters of the name are counted: digits, punctuation, spaces,
marks, joiners and emoji are ignored. The letters must be in one script, or be
Latin with Han, Hiragana and Katakana, or Latin with Han and Bopomofo, or Latin
with Han and Hangul, or Han with one of those scripts, so `héros 猫` is kept.
A Cyrillic `а` in `pаypal` (Latin with Cyrillic) is refused, and so is any
other mix the standard does not allow, such as Latin with Greek or Cyrillic.

Every insert refuses a name whose skeleton, as defined by UTS #39 and given by
the `skeleton` function of `unicode-security`, equals the skeleton of a
different name in the same collection. The skeleton maps look-alike characters
to one form, so the Cyrillic `с`, `о` and `р` become Latin `c`, `o` and `p`.
The comparison ignores letter case too, so `Cop` beside `cop` is refused. The
name is lowercased character by character with the Unicode lowercase mapping,
and a final sigma is folded into sigma, so `ΟΔΟΣ`, `οδος` and `οδοσ` share one
key. This is not full case folding: `ß` and `ss` stay different names. The same
rule is the `casefold` SQL function, the name normalisation and the search.
Each entry stores that key in a `name_skeleton` column that the database
requires (`NOT NULL`), under a `UNIQUE (collection, name_skeleton)` constraint.
Inside the write transaction the name is first looked up by that key, and a
clash is refused with the name already held. The constraint is the backstop for
two concurrent writers: when it fires, the same lookup finds the clashing name.
So `add` (CLI, MCP `bank_add`, HTTP upload) and `import` refuse the same names,
two concurrent adds of confusable names store at most one of them, and the
lookup is an index hit whatever the size of the collection. An HTTP upload
answers `409 conflict`, like an exact duplicate.

The bank predating the key is migrated when it opens. Its keys are filled in
from the names, oldest entry first. An entry whose key is already held by an
older entry keeps its existing row, with the key `skeleton`, a NUL character
and the entry id, so the open never fails. Such a pre-existing clash stays
stored and only a new name that reads the same is refused.

An import lists a refused `сор` image beside `cop` in `failures`, with a reason
that names both names, and leaves the image out. An exact repeat of an existing
name is still skipped, not refused, and a refused image does not block the
names after it. A dry run checks the same names against the collection and the
images it would have added, in batch order. When another writer takes the
clashing name between that check and the write, the image is listed in
`failures` with the same reason.

When the rows of a batch are stored but removing an unreferenced blob fails
afterwards, the images stay stored and counted as added. The failure is listed
in `cleanup_failures` (a `cleanup` line in the text output) and the blob is left
for `gc`, not listed in `failures`.

## Linking an image to its job

A manifest is free-form JSON: the importer does not require a schema. For
each image, at its path relative to the batch, it looks at every JSON object
inside the manifest and keeps the best match, the highest rank first:

1. **path**: a string field of the object (or a string in one of its
   arrays) is that relative path, or ends with `/<relative path>`;
2. **file name**: a string field is the file name, or a path ending the
   relative path, such as `north/frame_0.png`;
3. **folder**: a string field is the path of a folder that contains the
   image, relative to the batch, so `sources/anim` for
   `sources/anim/north/frame_0.png`; a longer prefix such as `x/sources/anim`
   is not that path. The longest such folder wins (animation frames under one
   job);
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
matched fall back to the other objects. A key outside the allowlist is written
as `?` in such a pointer, so no key name that is not allowed reaches the report.
Each job keeps only its own key or position and a link to its parent, so the
memory held for the jobs grows with the manifest, not with its depth times its
key lengths. The locations are budgeted: a manifest may hold at most 1048576
objects and arrays and at most 4194304 values in all, scalars included. The
budget is counted while the manifest is read, so the importer never builds
more of the document than the budget allows. A manifest past either count, or
a text of more than 16 MiB (16777216 bytes) given to the parser, is refused
whole, with its path and the reason, and the images of the batch are still
imported without its jobs.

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

The options of one job may not exceed 16384 bytes (16 KiB), counted as the
canonical JSON text of the object once the secret filter below has run. The
check runs once per job, when the manifest is linked. A job over the cap is
refused as a whole: none of its images is imported, and `failures` gets one
entry for the manifest that names the job's pointer and its size. A job at or
under the cap keeps one shared copy of its options in memory, so its images do
not each hold a copy while they are linked. Each imported image still stores
its options in its own catalog row.

Scrubbing has a cost that grows with the jobs. Each job is scrubbed once when the
batch is described, to find its options size and its refusal, and a linked job keeps
that scrubbed copy for its images. The 16 MB manifest bomb limit was measured
before the separator and ignorable rules and has not been measured since. The
extra time is the one scrub per job, not a cost per image. The import does not
scrub the generation again when it stores it: the store step takes only a
generation the linker scrubbed, and that rule is held by the type, not by a
second pass.

An image with no match is imported without a generation record.

## Secrets

Every add path scrubs the generation before it is stored: an import, the CLI
`add`, `POST /v1/entries` and the MCP tools. In the metadata and in a
generation's `options`, credential-shaped values are redacted and unknown keys
are dropped at every depth. This is not a guarantee: a plain-text password
under an allowed key (`description`, `prompt`, `name`) is stored unless it
matches a credential shape, free text under `prompt` is kept as written, and
a secret spread over several lines can keep its later lines in clear (see the
multi-line rules below).
The manifest is an allowlist, not a denylist: only the keys below are kept.
Every other key is dropped at any depth, together with its whole value, so a
secret never has to be guessed by its name. The keys are:

`action`, `batch`, `candidate_grid`, `candidates`, `client`, `client_version`,
`color_palette`, `date`, `delay_ms`, `description`, `detail`, `direction`,
`first`, `first_frame`, `frame`, `frame_count`, `frames`, `frames_rendered`,
`grid`, `guidance`, `height`, `imagesize`, `kept`, `kind`, `last`,
`last_frame`, `mask`, `method`, `model`, `modelname`, `name`, `negative`,
`negativedescription`, `no_background`, `outline`, `output`, `outputsize`,
`palette`, `post_processing`, `postprocess`, `prompt`, `purpose`, `seed`,
`shading`, `size`, `source`, `steps`, `style`, `style_image`, `subject`,
`text_guidance_scale`, `tier`, `tool`, `view`, `width`, `window`.

They are the fields the import reads, and the generator fields it stores. The
pixellab manifests of the generator add the structured fields of that group:
the root `batch`, `date`, `tool`, `tier`, `client` and `client_version`, and
the per-image `output`, `source`, `grid`, `kept`, `style_image`, `first_frame`,
`last_frame`, `frame_count`, `text_guidance_scale`, `candidates`, `window`,
`postprocess`, `post_processing`, `no_background`, `candidate_grid`, `first`,
`last`, `frames`, `frames_rendered`, `delay_ms`, `kind`, `method`, `mask`, and
`color_palette` inside `style`. The infrastructure and free-form keys of those
manifests stay out: `endpoint`, `api`, `run`, `enhance_prompt`, `shipped_to`,
`note` and `notes`. A key inside an allowed object is judged by the same list,
so `tool.script` is dropped. An object left empty by that filter is
dropped too, so a `tool` holding only dropped keys is not stored as `{}`, and
it counts as one dropped key. The keys `x` and `y` are kept
only inside `window` and `mask`, so `window.x` and `mask.y` are kept while a
top-level `x` or `style.x` is dropped. A
key is folded before it is compared: only ASCII letters and digits are kept,
lowercased, so `image_size`, `image-size`, `ImageSize` and `IMAGESIZE` are
all `imagesize`, and `negative-description` is `negativedescription`. A key
with any non-ASCII character is never folded into an allowed key, so a
Cyrillic `р` or `а`, or a fullwidth `ｐａｓｓｗｏｒｄ`, is dropped even when it
looks like an allowed name. NFKC normalisation is deliberately not applied:
it would only turn non-ASCII keys into ASCII ones, and dropping them is safer.

Keys outside the list, such as `auth`, `authMode`, `session`, `sessionId`,
`tokenCount`, `max_tokens`, `password`, `api_key`, `p@ssw0rd`, `$ecret` or
`seed2`, are dropped with their values, whatever those values are. A
`seed` key is kept whatever its value, and so are `steps`, `width` and the other
listed keys, but their string values still go through the credential rules
below. Each dropped key is counted per file in the report (see Report); a drop
is not a failure, and the rest of the file is imported.

Every string value is scanned for credential shapes, whatever its key. A match
is redacted and the key is recorded as holding a credential:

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
  a hex digest of 32 or more characters that holds an `a` to `f` letter, or a
  base64 or base64url blob of 24 or more characters with no space, a lowercase
  letter, an uppercase letter and a digit (`9f86d081...`,
  `wJalrXUtnFEMI/K7MDENG/...`). A string made only of digits is exempt, so a
  long numeric `seed` is kept. Accepted consequence: a prompt or description
  that is only a sha256 hex digest or a base64 blob is redacted, and an opaque
  value of fewer than 24 characters such as `Zq8LmPw7RtYv9BnKx3Hd` is kept;
- the user and password of a URL (`https://user:pass@host`) are removed and
  the URL is kept. When a `:` follows the user, everything up to the last `@`
  before the next whitespace, `?` or `#` is removed, so a password holding a
  `/` or an `@` (`https://bob:hunter/22x@host`, `https://bob:p@ss@host`) goes
  whole. A browser ends the authority at the first `/` as well, but a raw `/`
  in a typed password is a common leak, so the `/` stays inside the password
  here. An `@` after a `?` or a `#` belongs to the query or the fragment, so
  `http://h:8080/?to=a@b.example` is kept. Accepted over-redaction: a host
  with a port and an `@` later in the path reads as userinfo, so
  `http://localhost:8080/@scope/pkg` becomes `http://scope/pkg`;
- a password written as `user:password@host` without a scheme, as in
  `ssh admin:hunter2@10.0.0.5` or `db user:pw@db.internal:5432`, loses the
  user with the password and keeps the host: `ssh [redacted]@10.0.0.5`, as
  the URL rule above drops the user too. The
  host after the last `@` before the next whitespace must be an address: an
  IPv4 address, a bracketed IPv6 address, `localhost`, a dotted name whose
  last label starts with a letter and has two or more characters, or any one
  label followed by a port (`cache:6379`). The password is everything up to
  that `@`, so a password holding a `:` or an `@` goes whole. A user glued to
  a label by a colon goes with it, so `conn:admin:pw@db.internal` becomes
  `[redacted]@db.internal`. A user right after `//`, `:`, `@` or
  `[` is not read, so a URL is left to the URL rule above. Prose keeps its
  ratios and times: `ratio 3:2@60fps`, `time 10:30@home`, `16:9@1080p` and
  `aspect 4:3@1.5x zoom` are kept, because `60fps`, `home` and `1.5x` are not
  addresses. A mail label or address scheme before the colon (`mailto`,
  `mail`, `email`, `from`, `to`, `cc`, `bcc`, `reply-to`, `sender`,
  `contact`, `author`, `sip`, `sips`, `xmpp`, `tel`, `im`, in any case) is not
  a user, so `mailto:bob@example.com` and `email:bob@example.com` are kept,
  and so is `see/mailto:bob@example.com`, since a user starts after a `/`.
  The label is the whole user, read by its letters and digits in any case,
  so `Reply-To` and `reply.to` both name `replyto`.
  Accepted over-redaction: another word glued to an address by a colon, such
  as `maintainer:bob@example.com`, becomes `[redacted]@example.com`, and a
  time glued to a dotted name (`10:30@cafe.paris`) becomes
  `[redacted]@cafe.paris`;
- a `NAME=value` or `name: value` pair whose name holds a secret word keeps the
  name and loses the value. The name is folded before it is matched: literal
  `\uXXXX` escapes decoded once, before the name is split into words or at a `$`
  or `@`, then NFKD applied, then every code point that is
  Default_Ignorable_Code_Point, a variation selector, the Arabic tatweel U+0640,
  or a Format, Nonspacing Mark or Enclosing Mark dropped, then every Unicode
  whitespace, `_`, `-` and `.` removed, then the confusables skeleton with the
  marks it leaves dropped too and lowercased again, so `pаssword=` (Cyrillic а),
  `péssword=`, `ｐａｓｓｗｏｒｄ=`, `pass_word:`, `p.a.s.s=`, `passworđ:` (the skeleton
  of `đ` is `d` with a stroke), `ꓑassword:` (the skeleton of the Lisu `ꓑ` is a
  capital `P`) and `api key:` all name a secret. A separator is any other code
  point that is not alphanumeric, or whose NFKD form holds no alphanumeric, or a
  letter whose confusables skeleton holds no alphanumeric, so `:`, `=`, `：`,
  `＝`, `∶`, a spacing mark, a symbol such as `→`, and a modifier letter that
  looks like a quote (U+02BC, U+02B9, U+02C8, U+02EE, so `password` U+02BC `,
  hunter` loses `hunter`), the saltillo U+A78C `ꞌ` (a quote) and U+2CC7 `ⳇ` (a
  slash) all separate a key from its value, while `ª` and U+02E1 fold to a
  letter and stay in the key. A letter whose skeleton is `$`, `@`, `_`, `-` or
  `.` stays in the key as that symbol, so `paֆֆword: x` (the skeleton of the
  Armenian `ֆ` is `$`) reads `pa$$word` and loses `x`. Whitespace is not a
  separator. The key is read on the pieces each character folds to, one piece at
  a time: a character whose NFKD pieces hold a separator separates at that piece
  (`password⑴hunter` folds to `password(1)hunter` and loses `hunter`, and so do
  `passwordŉ`, `credentiaŀ` and `credentia¼`), and a symbol whose NFKD pieces
  are all alphanumeric, or whose skeleton is, stays in the key as those letters
  (`toke㎱` reads `tokens`, `passwor㏈` reads `passwordB`, `bypass™` reads
  `bypassTM`, `secre₮` reads `secret`), so each of them before `: hunter` loses
  `hunter`;
- a secret word (`password`, `token`, `secret`, `passwd`, `passphrase`,
  `credential`, `authorization`, `api_key`, `private_key`, `access_key`,
  `account_key`, `secret_key`, and `pwd` or `pass` at the end of a word, so
  `db_pass`, `dbpass`, `mypass`, `rootpwd`, `adminpassword`, Azure `AccountKey=`
  and `SharedAccessKey=` match). A closed list of ordinary words that end in
  `pass` stays kept, with its plurals: `bandpass`, `bypass`, `compass`,
  `encompass`, `gyrocompass`, `highpass`, `impass` (so `impasses`), `lowpass`,
  `multipass`, `overpass`, `surpass`, `trespass` and `underpass`; no ordinary
  word ends in `pwd`. Only the bare word, its plurals, a lowercase word it
  starts (`compassion`) and the word before a name separator (`bypass_mode`)
  stay kept: glued to anything else, an ordinary word names a secret like any
  other, so `bypass2`, `bypass2x`, `compass1`, `surpassValue`, `compass山` and
  `compasses2` lose their value. A word that only starts with `pass` is not a
  secret word either (`passage`, `passport`). Any other word glued before
  `pass`, Latin or not, names a secret, so `mycompass: x`, `山道pass，x`,
  `ключpwd=x`, `パスワードpassword: x` and `山道compass: north` lose their value. A
  compound name matches in one word or spaced: `secretkey`, `secret key`,
  `apikey`, `api key`, `privatekey` and `accesskey` all name a secret. A secret
  word followed by a plural `s` or `es` (`passwords`, `secrets`, `tokens`,
  `passes`) names a secret too. Glued to anything else, a secret word or its
  plural names a secret unless what follows folds to a lowercase Latin letter,
  `a` to `z`, that continues the word (`tokenizer`, `secretary`, `passport`,
  `passwordsx`, and `secretаry` with a Cyrillic `а`): a digit (`password2`,
  `pass1`, `token2`, `password2fa`, `token1st`, `passwords2x`), an uppercase
  letter that starts a camelCase word (`SecretKey`, `passwordConfirm`,
  `tokenValue`, `apiKeyValue`, `SecretString`), any letter that folds to
  something else, whatever its case or script (`passwordб` since the skeleton of
  `б` is `6`, `passwordθ` since the skeleton of the lowercase `θ` is a capital
  `O`, `passwordʦ` which reads `ts`), or any other character names a secret
  whatever follows it, and so does the rest of that word (`passwordHash_v2:`).
  Whitespace or a name separator (`_`, `-`, `.`) ends the word first, so
  `password_x` is read as a name of its own. A `$` or `@` is not a letter and
  does not continue the word, while the name before it is still read with it as
  `s`, `a` or `e`: `pa$$Value:`, `P@$$Id:` and `passphras@Value:` name a secret.
  A capital that is not ASCII (the Lisu `ꓑ`, the Cyrillic `А`, the Greek `Α`,
  the fullwidth `Ａ`, the numeral `Ⅰ`, the Kelvin sign `K`, `İ`) never continues
  the word, not even after an all caps run, so `PASSWORDА: x` and `TOKENＡ=x`
  lose `x`. A secret word written in such capitals loses its value even when
  more of them follow, so `ＳＥＣＲＥＴＡＲＹ: x` loses `x` while `SECRETARY: x` is
  kept. An uncased letter whose skeleton is a lowercase letter (the
  Lisu `ꓲ`, the Arabic `ه`, the Hangul jamo ieung) does not continue the word,
  so `passwordꓲ: x` loses `x`. An all caps secret word followed by a camelCase
  word counts the same way, the last capital of the run starting the camel word:
  `PASSWORDValue`, `TOKENId` and `APIKEYValue` name a secret, while `TOKENizer`
  is kept. One capital alone at the end of an all caps secret word is a label,
  not the start of a longer word, so `PASSWORDA`, `TOKENX`, `SECRETZ`,
  `PASSWORDA2` and `PASSWORDAValue` name a secret. A second capital continues
  the word, and a word that stays in capitals to its end is kept (`TOKENIZER`,
  `SECRETARY`, `PASSPORT`), while one that turns to lowercase is not
  (`TOKENIZer`, `PASSWORDABvalue`). One or two words of a closed list glued to a
  secret word or to its plural name a field of that secret, so they name a
  secret in any case, even though their letters would continue the word: `code`,
  `data`, `file`, `hash`, `id`, `key`, `name`, `path`, `salt`, `string`, `text`,
  `url` and `value` (`PASSWORDHASH`, `passwordhash`, `tokensfile`,
  `TOKENKEYVALUE`, `passwordfilename`, `API_KEYID`). Any other glued word keeps
  its value (`PASSWORDAB`), and so do three field words in a row. After `pass`
  or `pwd` the rule holds only when they start the word, so `COMPASSDATA: x` is
  kept, and it needs the words glued, so `the token value: x` and `token sid: x`
  are kept. The `E` that follows one of the ordinary words listed above
  (`impass`, `compass`) is not a label, so `IMPASSE: x` is kept. Some ordinary
  words end on a lone capital and lose their value: `PASSE`, `PASSE-PARTOUT`,
  `PASSY`, `SECRETE` and `BIPASSE`.
  The suffix is read on the folded name, so a letter that folds to `s`
  or `e` (`ｓ`, `ѕ`, `ſ`, `ś`) is a plural and a digit that folds to one (`²`,
  `₂`, `①`) is a digit: `passwordѕ: x` and `pass²=x` lose `x`. A code point the
  fold drops (a zero width space, a combining accent, a soft hyphen, a tatweel)
  does not break the word, so `password\u200bValue: x` loses `x`. A lowercase
  suffix that is not a plural does not: `tokenizer: bpe`, `secretary: Ann`,
  `passport: blue` and `passwordless: true` are kept. The suffix ends at
  whitespace, so `a passwordManager daily, x` is kept. A letter of a script
  written without word spacing (Han, Kana, Hangul, Thai, Arabic and Hebrew
  letters, an iteration mark such as U+3005 `々`, a repetition mark such as
  U+0E46 `ๆ`) folds to no Latin letter, so glued after a secret word it names a
  secret: `password々: x`, `passwordๆ: x`, `secreㄒ令: x` and `pass山道: x` lose `x`,
  while `passwordª: x` is kept since `ª` folds to `a`, and so is a letter that
  Unicode 18 added when it folds to a Latin one, such as U+209D (subscript w).
  The suffix is read on the NFKD pieces of a character, and a character
  continues the word only if every piece that is not a name separator continues
  it, so a Hangul syllable whose first jamo is ieung (`password아: x`,
  `token안=x`), an Arabic ligature whose first piece folds to a Latin letter
  (U+FC51, U+0675) and a letter with a mark that folds to a separator
  (`passwordẚ: x`, `passwordŀ: x`) all lose `x`. A plural keeps naming a secret
  through a name separator or one of its look-alikes, so `passwordsˍ: x`,
  `tokensー=x` and `passwords_: x` lose `x`.
  After whitespace or a plain word it does not: `pass 山道: north` and
  `passage山: north` are kept. Such a secret word may be wrapped in quotes and
  may have spaces, tabs, a newline or a no-break space before its value. The
  rest of the line after its separator is replaced, whatever its words, so
  `password: correct horse battery staple` loses all of it. A quoted value
  (`"password": "two words"`, `token = 'a b'`, `"ab\"c"`, or a value holding a
  newline) is replaced through its closing unescaped quote and the rest of that
  line; without one, the rest of the text is replaced. A secret word inside a
  replaced value is still read, and when its own value reaches further, the
  replacement grows to cover it, so in `pass: abc token:` with the token on the
  next line, both lines are replaced;
- a token with a well-known prefix (`ghp_`, `gho_`, `github_pat_`, `glpat-`,
  `xox?-`, `hf_`, `sk-`, `AKIA`, `AIza`) is replaced;
- a token with a distinctive provider shape is replaced when its tail has the
  provider's charset and length: npm `npm_`, PyPI `pypi-AgE`, SendGrid `SG.x.y`,
  Google `ya29.` and `GOCSPX-`, DigitalOcean `dop_v1_`, `doo_v1_` and `dor_v1_`,
  Grafana `glsa_` and `glc_`, the other GitLab tokens (`glrt-`, `gldt-`,
  `glptt-`, `glft-`, `glsoat-`, `glcbt-`, `glimt-`, `glagent-`), a Discord bot
  token (three dotted base64url parts, the first starting with `M`, `N` or `O`
  and decoding from base64 to a snowflake of 17 to 20 digits, so a dotted file
  name is kept), Slack `xapp-`, AWS `ASIA` with exactly 16 more characters,
  Shopify `shpat_`, `shpca_`, `shppa_` and `shpss_`, Square `sq0atp-` and
  `sq0csp-`, Vault `hvs.` and `hvb.`, Doppler `dp.pt.`, Postman `PMAK-`, Linear
  `lin_api_`, PlanetScale `pscale_tkn_`, Docker `dckr_pat_`, Atlassian `ATATT3`,
  Stripe webhook `whsec_`, Sentry `sntrys_` and `sntryu_`, New Relic `NRAK-`,
  age `AGE-SECRET-KEY-1`, Databricks `dapi`, Mailgun `key-` with 32 hex, Twilio
  `SK` with 32 hex, Mapbox `sk.eyJ`, Pulumi `pul-`, Figma `figd_`, Notion
  `ntn_`, Supabase `sbp_`, Replicate `r8_`, Groq `gsk_`, Perplexity `pplx-`, xAI
  `xai-`, LangSmith `lsv2_`, RubyGems `rubygems_`, Heroku `HRKU-`, and a
  Telegram bot token (`123456789:AA...`, also inside a URL path). Words that
  only start like a prefix (`npm_config_cache`, `ASIAN-FUSION`, `SG. Singapore`,
  `ASIAPACIFICREGION2024`) are kept, because the tail is too short, too long or
  has the wrong charset;
- a token from the two rules above, a JSON Web Token or a Stripe-style key is
  also found when it is disguised. The text is read through a second view in
  which every Default_Ignorable, Format, Nonspacing Mark or Enclosing Mark code
  point (the zero-width U+200B, U+200C, U+200D, U+2060 and U+FEFF among them)
  is skipped, and so is a character whose NFKC form holds only such points
  (the halfwidth voiced marks U+FF9E and U+FF9F). Every other non-ASCII character whose NFKC form is ASCII
  reads as that form (the fullwidth `－`, `．` and `ｇ`, so `sk－...` and a
  JWT split by `．` are redacted whole). A dash look-alike from the table the
  key names share (U+2E3A, U+2E3B and U+FE31 read as `-`, U+2017 as `_`)
  reads as that symbol, and so does every character whose confusables
  skeleton is only the katakana prolonged sound mark U+30FC: U+30FC itself,
  its halfwidth form U+FF70, the em dash U+2014, U+2015, the box lines
  U+2500 and U+2501 and the CJK `一`. So `skー...` and `sk` then U+2014 then a tail are redacted,
  while `スーパー` is kept since no token shape matches it. Any other
  character whose confusables skeleton is an ASCII character reads as that
  character, in the same case when the skeleton has an upper and a lower
  form. So `ghр_` with a Cyrillic `р`,
  `ｇｈｐ_`, `AKΙA` with a Greek `Ι`, `nрm_`, and `ghp_` or a JWT split by a
  zero-width space are redacted. Only the span of the original text that the
  disguised token covers is replaced, so the characters around it (a Cyrillic
  word, `東京`, `café`, a zero-width joiner outside the token) are kept as
  written. A match whose span is plain ASCII is left to the rules above only
  when the same rule, run on the text as written, finds that exact token. A
  zero-width joiner, a combining mark or a variation selector glued before a
  token, or after an `AKIA` or `ASIA` key, hides the word boundary from the
  rules above, so the token is redacted from the view and the glued character
  is kept: `-\u{200D}ghp_...` becomes `-\u{200D}[redacted]`. Words in other
  scripts are kept because a match still needs the provider's
  prefix, charset and length (`ск-мостовая` is kept). The schemeless
  `user:password@host` shape above is read through the same view, so
  `ssh josé:hunter2@10.0.0.5`, a zero-width character in the user or the
  host, a fullwidth `＠` or `：`, fullwidth digits or a Cyrillic `а` in the
  host do not hide a password, while `café 3:2@60fps` and
  `mailto:josé@example.com` are kept. The URL userinfo shapes are read
  through the view as well, so a zero-width character, a soft hyphen or a
  fullwidth `：` between the scheme and `//` does not hide a password:
  `https\u{200B}://admin:hunter2@db.example.com/x` becomes
  `https\u{200B}://[redacted]@db.example.com/x`. There the user and the
  password become `[redacted]` and the `@` stays, since the disguised scheme
  is kept as written. The other shapes that keep a label (`Bearer`,
  `Cookie:`, `Authorization:`) are not read through the view, so a disguised
  cookie value keeps its label: `cookie: s\u{200B}id=abc` becomes
  `cookie: [redacted]`. Each distinct character is folded once per pass over
  the text, unless another character whose code point ends in the same 10
  bits takes its memo slot: two such characters read in turn are folded
  again at each turn;
- the value of a SAS signature parameter (`?sig=`, `&sig=` or `;sig=`) is
  replaced up to the next `&`, `#`, whitespace, quote, angle bracket or square
  or closing bracket, so the rest of the URL, its closing quote and a second
  scrub of `sig=[redacted]` are left as they are. A signature that runs to the
  end of its line keeps going over the wrapped lines that continue it (see
  the multi-line rules below). A bare `sig` label in prose
  (`sig: Monet style`) is not a secret;
- a JSON Web Token (three base64url parts, the first two starting `eyJ`) is
  replaced;
- a Stripe-style key (`sk_live_`, `sk_test_`, `pk_live_`, `pk_test_`,
  `rk_live_`, `rk_test_`) is replaced;
- a `Cookie:` header keeps its word and loses its `name=value` pairs.
- a private key block is replaced whole by one `[redacted]`, from its
  `-----BEGIN ... PRIVATE KEY-----` line through its
  `-----END ... PRIVATE KEY-----` line. This covers every kind (`PRIVATE KEY`,
  `RSA`, `EC`, `DSA`, `OPENSSH`, `ENCRYPTED`, `SSH2 ENCRYPTED` and a
  `PGP PRIVATE KEY BLOCK` with its armor headers), in any case, with two or more
  dashes, with LF or CRLF line ends, indented, quoted, or written on one line
  with JSON-escaped `\n`. The BEGIN line needs no closing dashes. A block whose
  END line is missing is redacted to the end of the text: a key cut short is
  still a key, and the importer cannot tell where its body stops. Text before
  the BEGIN line is kept. The rest of the END line is redacted, as after any
  secret word, so a key written on one line with `\n` takes the rest of that
  line with it. A value after a secret word inside the block reaches as far as
  it would without the block, so a quote opened inside it is redacted through
  its closing quote. An END line that stops at its dashes takes the next line
  with it, as a secret word with nothing after it on its line does. The lines
  after that are kept. A certificate or a public key is not touched. A block
  written without dashes (`BEGIN RSA PRIVATE KEY` on its own line, with `BEGIN`,
  its labels and `PRIVATE KEY` in capitals) is redacted the same way when a body
  line of 40 or more base64 characters follows it, after any armor headers such
  as `Proc-Type:`, through its `END ... PRIVATE KEY` or to the end of the text.
  Without such a body line it is prose and is kept, so
  `BEGIN PRIVATE KEY art, neon green` stays, and so does
  `Begin by making a private key` whatever follows it;
- a PuTTY key file is replaced whole by one `[redacted]`, from
  `PuTTY-User-Key-File-` through the hex value of its `Private-MAC:` line, or
  to the end of the text when that line is missing. The line after it is
  kept;

Ordinary prose and counts are not touched: `task-manager`, `max_steps=256`,
`a red fox`, and sentences with no secret word before a separator stay as they
are. A secret word followed by a separator (`a token: a gold coin`) loses the
rest of its line, because the importer cannot tell a secret from prose there.
Punctuation that ends a sentence or a clause is a separator too, even after a
plain lowercase secret word such as `pass`, `password`, `token` or `secret`:
a run of `,`, `.`, `!`, `?`, `)`, `]`, `}`, `"` or `'` (or a compatibility or
look-alike form of one), a hyphen, spaced or not, an em dash (U+2014, U+2015,
U+2E3A, U+2E3B, U+FE31) and a CJK full-width comma, full stop, closing
bracket, `!` or `?`. No word after it is read as prose, because a letter-only
password such as `hunter`, `swordfish` or `dragon` is also a dictionary word
and no rule on letters, words or clauses can tell the two apart. So
`password, hunter`, `password - hunter`, `my token. Swordfish`,
`the secret! hunter`, `(pass) hunter`, `password, which is hunter` and
`pass, hunter` lose the rest of their line, and so do the same shapes with an
em dash (`password` U+2014 `hunter`, spaced or not) or a CJK comma or full
stop (`password` U+FF0C `hunter`). No leak remains for this shape. A quote of
any script opens a value (`pass, "x"`, `pass,` U+201C `x` U+201D, `pass,`
U+FF02 `x` U+FF02, `` pass, `x` ``, `pass` U+3001 U+300C `x` U+300D). A
colon or equals look-alike is always a separator, and so is any other
punctuation, such as an opening bracket: `pass (the ball), stadium` still
becomes `pass ([redacted]`. Whitespace alone is still not a separator, so
`my db password is hunter2` is kept as written.

Some ordinary lines lose a value too, because the value after a secret word
and its separator is replaced whatever it looks like. These are accepted
over-redactions, not bugs: `password_length = 12` becomes `password_[redacted]`,
`let token = get_token();` becomes `let token = [redacted]`, `pwd = /home/shan/dev`
becomes `pwd = [redacted]`, `Token: 12 tokens remain on the card.` becomes
`Token: [redacted]`, and `name: pass-through mode` becomes `name: pass-[redacted]`.
A suffixed secret word is in the same family: `max_tokens=256` becomes
`max_tokens=[redacted]`, `let mut passes = 1;` becomes
`let mut passes = [redacted]`, `"band_passes": [` becomes
`"band_passes"[redacted]`, `Vec<TokenPattern>,` becomes
`Vec<TokenPattern>[redacted]`, and `once the deadline passes")` becomes
`once the deadline passes"[redacted]`. A word glued before `pass` that is not
on the list of ordinary words is in the same family too:
`images/battlepass/ticket.png` becomes `images/battlepass/[redacted]`.
An address or handle whose local part, an `@` read as `e` and its domain label
spell a secret word is in the same family: `mail privat@key.dev, thanks` becomes
`mail privat@key.[redacted]`.
A prompt where a secret word ends a clause loses the rest of its line for the
same reason: `a mountain pass, snowy peaks` becomes
`a mountain pass, [redacted]`, and `the token. A gold coin`,
`keep the secret! a quiet forest`, `(a mountain pass) at dawn`,
`a mountain pass - snowy peaks` and `a mountain pass` U+2014 `snowy peaks` are
cut after the punctuation the same way.
Narrowing them, for example by requiring a value that looks like a secret, is a
product decision.

Most rules are bounded by a line, so a secret spread over several lines can
keep its later lines in clear. Only three shapes reach past a line break: a
private key block, redacted whole through its END line or to the end of the
text, a quoted value after a secret word, redacted through its closing
quote, and a wrapped value. A value is wrapped when a SAS signature of at least
16 characters after `sig=` runs to the end of its line (a shorter one, such as
`?sig=abc`, keeps the next line), or when an unquoted value after a secret word
ends its line with at least 16 characters of a base64 or query alphabet
(letters, digits, `+`, `/`, `=`, `%`, `&`, `;`, `.`, `_`, `~`, `-`) and no
trailing space. Each following line that holds a single piece of that alphabet,
indented or not, with a digit or one of `+`, `/`, `=`, `%`, `&`, `;`, and at
least 16 characters long, is redacted with it. A shorter piece is redacted
only when it ends in `=` or `%3D` padding, and it ends the value. The first line
that does not qualify, such as a prose line, a line with a space or a short
word, is kept. So `AccountKey=` then a 40 character base64 line then its
second half on the next line then `the image shows a lake` loses both base64
lines and keeps the last one. A private key block, a URL password or a provider
token that is removed keeps the reach of any secret word inside it: what that
word would have redacted after it, on its line or on the next, is redacted all
the same. Every other rule stops at the first line break:
`password: hunter2` then `  tail-of-the-secret` on the next line loses
`hunter2` and keeps the second line. A newline between the separator and the
value is skipped, so `password:` then `hunter2` on the next line loses
`hunter2` and keeps the lines after it. `token = "abc` then `def" tail` on the
next line loses both lines through the end of the second one, and
`token = "abc` then `def` with no closing quote loses the rest of the text.
The `Authorization:` and `Cookie:` headers lose only the rest of their line.
A whole-value opaque token is judged on the whole value, so a base64 blob
wrapped over two lines is kept, because the line break is not part of a
base64 alphabet; a token shape with a prefix never crosses whitespace.

A key is read five ways, and it is secret if any reading ends in a secret word
or equals a pass word. The readings are: each decimal digit as its ASCII digit
value, from any script; each character as its look-alike letter, so `١` and `٥`
read as `l` and `o`; each digit as a leetspeak letter, `0` as `o`, `1` as `l`,
`3` as `e`, `4` as `a`, `5` as `s` and `7` as `t`; and the same leetspeak
reading with `1` as `i`, once with `@` as `a` and once with `@` as `e`. In the
three leetspeak readings only, `$` reads as `s`; `@` reads as `e` in addition
to `a`, never instead of it. So `pa55word`, `t0ken`, `tok3n`, `p4ssword`,
`pass w0rd`, `credentia1s`, `passw٥rd`, `pr1vatekey`, `pa$$word`, `p@ssword`,
`p@$$w0rd`, `$ecret`, `tok@n`, `t0k@n`, `s@cr@t`, `cr@dential` and `privat@key`
are redacted. In the other readings `$` and `@` start
a new name, and the part after the last one is read on its own, so `$pass`,
`@pwd`, `my$pass`, `user@pwd` and `$token` are redacted while `US$5` and
`user@host` are not over-redacted. An escaped symbol counts as the symbol, so
`\u0024pass`, `\u0040pwd` and `my\u0024pass` are redacted too. The part
after each run of symbols is also matched against the pass words, keeping the
later symbols as look-alike letters, so `@p@ss`, `$pa$$`, `$p@$$`, `@pa$$` and
`my@a$pa$s` are redacted while `user@passage` and `$passable` are kept. A pass
word folds to at most four letters, each symbol run inside it holds at least
one, so only the parts after the last four runs are kept, each until it grows
longer than a pass word. An escaped `_`, `-`,
`.` or space ends a word like a raw one (`x\u005fpass`). A word
ends only when another character follows its separator, so `pwd_` and
`pwd\u0020` still read as `pwd`.
A character whose NFKD form is `$`, `@`, `_`, `-` or `.`, such as the
fullwidth `＄`, `＠` and `＿` or the small `﹩` and `﹫`, reads as that
character everywhere in a key, so `p＠ssword`, `pa＄＄word`, `＄ecret`, `p﹫ss`
and `api＿key` are redacted exactly as their ASCII forms are. So does a
hyphen or full-stop look-alike from the Unicode confusables list that is not a
compatibility form: the hyphens U+2010, U+2011, U+2012, U+2013 and U+2043, the
minus signs U+2212, U+02D7 and U+2796, U+FE58, U+06D4, U+1BF3 and U+10191 read
as `-`, and the full stops U+3002, U+FF61, U+0701, U+0702, U+A60E, U+ABEC,
U+10A50 and U+1D16D read as `.`, so `api‐key`, `access−key` and `private。key`
are redacted like `api-key`, `access-key` and `private.key`. Dashes, long
vowel marks and middle dots joining two words read as joiners the same way:
U+2014, U+2015, U+2E3A, U+2E3B, U+FE31, U+05BE, U+1806, U+2E17, U+301C and
U+30FC read as `-`, U+00B7, U+2027 and U+0589 read as `.`, and U+2017 and
U+02CD read as `_`, so `api` U+2014 `key: x` and `pass` U+30FC `word = x`
lose their value. Each of them after a secret word, spaced or not, separates
a value like the punctuation above, so `password` U+2014 `hunter` and
`password` U+00B7 `hunter` lose `hunter`.
A circled or enclosed Latin letter after a key is a letter too, so `passwordⓐ` keeps its
value exactly as `passworda` does. Only the other symbols separate a key from its value.

The same rules apply to the job object that fills `options`, to the prompt,
the negative prompt, the model and the purpose. A prompt that held a
credential keeps its other words and is counted in the `redacted` total of
its file's `dropped_keys` entry. The report never names a key, dropped or
redacted; it counts them per file.

## Failures that stop one thing only

A `manifest.json` that cannot be read, is not valid JSON or is not a JSON
object is listed in `failures` with its path and the reason. That batch is
skipped whole: its images are not imported and its collection is not
described. Fix the manifest and import again. A manifest that is a symbolic
link, a named pipe, a device or any other non-regular file counts as unreadable
under the same rule: exactly one failure names the manifest, and nothing is
added from that batch.

A batch folder whose name normalizes to nothing (`!!!`) is listed in
`failures` with its path and left out; the other batches go on.

An image sitting directly in `<dir>` while its sub-folders hold batches is
listed in `failures` and left out: move it into a batch folder.

An image whose name is longer than 200 characters, holds a character a
name cannot hold, holds a Unicode format character, or is not valid UTF-8 is
listed in `failures` and left out; the rest of its batch goes on. A batch folder whose name is not valid
UTF-8 is listed in `failures` the same way.

The import root path itself is resolved, because the caller named it, so a
link given as the root is followed. Every symbolic link found under the root,
to a file or to a folder, is never followed. Each one is listed in `failures`
with the reason "a link is not followed", and the rest of the import goes on. A batch folder that is a
link is listed and not imported, even when it points inside the root or
outside it. A batch whose `manifest.json` is a link is left out, and the link
is listed with the reason "the manifest is a link". Dry run lists them too.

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

An image whose header declares more than 16384 pixels on a side, or more
than 64 Mpx in all, is refused with `unsupported_image` before its pixels
are ever decoded, and is listed in `failures` the same way.

## Report

The import answers with the number of collections seen, images added,
images linked to a job, images skipped, and `failures`: files with an image
extension whose bytes are not a readable image, listed with the reason and
left out without stopping the import.

`dropped_keys` lists, for each manifest and each image that lost a key or a
value, its path, `dropped` (the number of keys the allowlist dropped) and
`redacted` (the number of values redacted as credentials). No key name appears
in the report, in the CLI or in the JSON that the MCP `bank_import` tool
answers, so a secret-named key cannot leak through the output. The CLI prints one
`dropped keys` line per file, with its two counts:
`dropped keys`, the path, `dropped`, `redacted values`, `redacted`, tab
separated.

The three lists (`failures`, `cleanup_failures`, `dropped_keys`) share one
budget of 1000 named lines in total, whatever the kind. Past that, the extra
entries are not listed but counted exactly in `failures_omitted`,
`cleanup_failures_omitted` and `dropped_keys_omitted`, so a large import
returns a bounded answer.

Refusals and cleanup come first. When the budget is full, a new refusal or
cleanup message takes the place of the last listed dropped-key record, which
moves to `dropped_keys_omitted`. A dropped-key record never displaces anything:
past the budget it is only counted. So a batch with many dropped keys still
names its refusals, up to the 1000 lines.

The CLI prints the named lines, then, when any count is above zero, one tab
separated `omitted` line with a count per kind:
`omitted`, then `refused R, cleanup C, dropped keys D not listed`, where R, C
and D are the three counts.

Paths in the report are relative to the imported folder. A client reply follows
the rule in [mcp.md](mcp.md#paths-in-replies). The full path goes only to the
server's log and to the MCP server's stderr log.

## Idempotence

An image already present under the same name in the same collection is
skipped, so running the import again after a new batch only adds the new
images. `--dry-run` runs the same checks as a real import (manifest, secrets, image
validation) and reports the same counts and failures, but changes nothing.
