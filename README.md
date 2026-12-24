# Occtoo CLI

Official command-line interface for [Occtoo](https://occtoo.com).

## Install

macOS and Linux:

```bash
curl -fsSL https://get.occtoo.com | sh
```

Windows (PowerShell):

```powershell
irm https://get.occtoo.com/install.ps1 | iex
```

The script downloads the latest release for your platform, checks it against its SHA-256, and puts
`occtoo` in `~/.occtoo/bin` (`%USERPROFILE%\.occtoo\bin` on Windows), which it adds to your `PATH`:
in your shell's startup file on macOS and Linux, and for the user on Windows. Set `OCCTOO_VERSION` (for
example `v0.1.0`) for another release and `OCCTOO_INSTALL_DIR` for another folder. Running it again
updates the CLI.

The archives are also on the [releases page](https://github.com/Occtoo/cli/releases/latest), to
download by hand.

## Build from source

```bash
cargo install --path crates/occtoo-cli
```

The repository is a Cargo workspace: `crates/occtoo` is the Rust client library for the Occtoo API,
and `crates/occtoo-cli` is the `occtoo` binary built on it. The library is not published yet.

## Authentication

The CLI uses the first of these that is set:

| Method | How |
| --- | --- |
| Application | `OCCTOO_CLIENT_ID` and `OCCTOO_CLIENT_SECRET` environment variables |
| API key | `OCCTOO_API_KEY` environment variable |
| Your own account | `occtoo auth login`, which opens a browser to confirm a code |

Secrets are never passed as command-line flags. A browser sign-in is stored in the operating system
keychain.

```bash
occtoo auth login     # sign in through the browser
occtoo auth status    # show which credentials are in use and check them against the API
occtoo auth logout    # remove the stored session
occtoo whoami         # user, organization and roles, read from the access token
```

## Sources

```bash
occtoo sources list                     # in a terminal: type to filter, Enter shows the source
occtoo sources list --name chair --type media --output json
occtoo sources show products            # the source and its properties; long lists are searchable
occtoo sources create                   # answer prompts
occtoo sources edit products            # answer prompts, current values filled in
```

Create and edit also take JSON, from a file or stdin, so scripts and agents can drive them:

```bash
echo '{"id": "products", "name": "Products", "type": "Generic"}' | occtoo sources create --output json
occtoo sources edit products --file changes.json
```

A new source can carry its properties, in the prompts or in the JSON:

```json
{
  "id": "products",
  "name": "Products",
  "properties": [
    { "id": "sku", "displayName": "SKU", "type": "Text" },
    { "id": "tags", "type": "List", "delimiter": "," }
  ]
}
```

Properties and folders of an existing source:

```bash
echo '{"type": "Decimal"}' | occtoo sources properties set products price   # creates or changes
occtoo sources properties set products --file properties.json   # several at once, all or none
occtoo sources properties delete products price oldPrice        # asks first; --yes in a script
```

Folders are named by their path from the top of the source:

```bash
occtoo sources folders list media                   # every folder, by path
occtoo sources folders create media "campaigns/Spring 2026" --parents
occtoo sources folders rename media campaigns/Spring2026 "Spring and summer 2026"
occtoo sources folders move media campaigns/Spring2026 archive     # `/` is the top of the source
occtoo sources folders delete media archive         # with the folders in it and their entries
```

Emptying a source keeps the source; deleting it does not:

```bash
occtoo sources purge products --wait                # removes every entry, keeps properties and folders
occtoo sources delete products                      # refused while a card definition uses it
```

Entries come from a CSV, Excel or Avro file. The file is sent as it is read, so its size does not
matter:

```bash
occtoo sources import products products.xlsx        # shows the columns and first rows, then asks
occtoo sources import products export.csv --yes --output json
```

```csv
sku,name(en),name(sv),price,tags
sku-1,Blue chair,Blå stol,100.5,summer|sale
```

The column named `id`, or else the first column, is the entry id; every other column is a
property, `name(en)` being its value in one language. A value is read as the type of its property
(`100.5` is a number for a Decimal property), an empty cell clears the value of a property that
has a type, and a column without a property creates one. In an Avro file every record is an entry
and every field a property; `occtoo sources import --help` lists the field types. Rows that cannot
be imported are skipped and listed, with the reason, in a file named at the end, and the command
then exits with an error.

A few entries can also be typed in, or given as the JSON the API takes:

```bash
occtoo sources ingest products                      # answer prompts
occtoo sources ingest products --file entries.json  # {"entries": [{"id": "sku-1", "properties": [...]}]}
```

Single entries are read and deleted by id. The API cannot list the entries of a source:

```bash
occtoo sources entries show products sku-1 sku-2    # what is stored, one row per value
occtoo sources entries delete products sku-1        # asks first; --yes in a script
```

## Applications

An application is a client id and secret that a program signs in with, and a list of what it may
reach. `occtoo apps` is short for `occtoo applications`.

```bash
occtoo applications list --tag web
occtoo applications show <ID>
occtoo applications access                 # what an application can be given access to
occtoo applications create                 # prompts; prints the client secret, this once only
echo '{"name": "Storefront", "scopeKeys": ["..."]}' | occtoo applications create --output json
echo '{"tags": ["web", "eu"]}' | occtoo applications edit <ID>   # fields left out stay as they are
occtoo applications delete <ID>            # asks first; --yes in a script
```

## Managed tags

A managed tag is a list of values, plain or translated, that the organization maintains.
`occtoo tags` is short for `occtoo managed-tags`.

```bash
occtoo managed-tags list --type text
occtoo managed-tags show <ID>              # the tag and its values
echo '{"displayName": "Colors", "type": "Text"}' | occtoo managed-tags create
echo '{"displayName": "Colours"}' | occtoo managed-tags edit <ID>
occtoo managed-tags delete <ID>

occtoo managed-tags values list <TAG>
echo '{"key": "red", "value": {"singleValue": "Red"}}' | occtoo managed-tags values create <TAG>
echo '{"order": 2}' | occtoo managed-tags values edit <TAG> red
occtoo managed-tags values delete <TAG> red
```

## Lifecycles

A lifecycle is a list of steps, each with rules, that tells how far an entry of a card has come:
which step it is stuck at and which rules it fails. The API has no call that lists cards, so the
card definition id is always an argument.

A definition is one JSON document, too large for prompts: `create`, `edit` and `preview` read it
from `--file` or stdin. `occtoo lifecycles create --help` shows an example.

```bash
occtoo lifecycles list <CARD> --state ready
occtoo lifecycles show <ID>                        # state, and the steps of the pending definition
occtoo lifecycles preview <CARD> --file definition.json --sample-size 50   # saves nothing
occtoo lifecycles create <CARD> --file definition.json                     # saves a draft
occtoo lifecycles activate <ID>                    # waits until existing entries are assessed
occtoo lifecycles revision <ID> <REVISION>         # a definition that was activated
occtoo lifecycles delete <ID>                      # asks first; --yes in a script
```

Changing an active lifecycle goes through a pending definition, which does nothing until it is
activated:

```bash
occtoo lifecycles show <ID> --output json | jq .pendingDefinition > definition.json
occtoo lifecycles edit <ID> --file definition.json   # replaces the pending definition
occtoo lifecycles activate <ID>                      # or: occtoo lifecycles discard <ID>
```

`edit`, `activate`, `discard` and `delete` read the lifecycle right before they act and send its
version along (`If-Match`). `edit` replaces the whole pending definition, including what someone
else saved after you ran `show`.

To see what a lifecycle says about one entry, rule by rule:

```bash
occtoo lifecycles assessment <ID> sku-1            # the saved result; nothing is assessed
```

## Cards

A card definition says which properties of which sources make up the entries of a card. Property
changes are saved first and put to use later, as with lifecycles:

```bash
occtoo cards list --status active
occtoo cards show product                          # properties in use, and what is pending
occtoo cards create                                # prompts: pick a source and its properties
occtoo cards create --file card.json               # saves a draft
occtoo cards edit product --file changes.json      # saves pending property changes
occtoo cards activate product                      # waits until the entries are rebuilt
occtoo cards discard product                       # throws the pending changes away
occtoo cards delete product                        # for good; asks first, --yes in a script
```

`pendingChanges` in the JSON of `edit` replaces everything that is pending, so send the whole set.
`occtoo cards edit --help` shows the JSON.

Search the entries of a card. Flags cover the common questions; `--file` takes the whole request
as the API takes it. `occtoo cards entries search --help` shows the predicate syntax.

```bash
occtoo cards entries search products --properties name,price --sort price:desc
occtoo cards entries search products --lifecycle <ID> --state incomplete --count   # what is not ready
occtoo cards entries search products --segment summer --properties name            # what a segment holds
occtoo cards entries search products --facet brand --limit 1                       # which brands, how many each
occtoo cards entries search products --where '{"hasValue": {"property": "image"}}' --output json
occtoo cards entries search products --show-segments                               # which segments each is in
occtoo cards entries related products sku-1 productVariants --properties sku,size  # what a relation links to
```

Export entries of a card to a file. The command starts the export, shows its progress and saves
the file; the format follows the file name:

```bash
occtoo cards export products                              # products.csv in the current folder
occtoo cards export products --out products.xlsx --languages en,sv
occtoo cards export products --properties title,price --where '{"boolean": {"property": "active", "eq": true}}'
occtoo cards export products --id <EXPORT>                # pick up an export after Ctrl-C
```

## Segments

A segment is a named selection of the entries of a card, by a search predicate or by listed ids.

```bash
occtoo segments list products --status active
occtoo segments show products summer               # with the predicate it selects by
occtoo segments create products --file segment.json
occtoo segments edit products summer               # prompts, or JSON through --file or stdin
occtoo segments delete products summer             # asks first; --yes in a script
```

A segment takes only a part of the predicate language; `occtoo segments create --help` lists it.

## Selections

A selection is a saved description of content: the cards of one card definition, some of their
properties, the segments that limit them and the related cards that come with them.

```bash
occtoo selections list --name webshop
occtoo selections show webshopProducts             # its properties, segments and related cards
occtoo selections create                           # prompts: pick a card and its properties
occtoo selections create --file selection.json     # segments and related cards are JSON only
occtoo selections edit webshopProducts             # prompts, or JSON through --file or stdin
occtoo selections delete webshopProducts           # asks first; --yes in a script
```

`content` in the JSON of `edit` replaces the whole content. `occtoo selections create --help` shows
the JSON.

## Relations

A relation links the cards of two card definitions: a source card is related to the target cards
whose value of one property matches its own. Segments and destination endpoints follow relations.

```bash
occtoo relations list --source-card products
occtoo relations show productVariants
occtoo relations create                            # prompts: pick both cards and the properties
occtoo relations create --file relation.json
occtoo relations edit productVariants              # prompts, or JSON through --file or stdin
occtoo relations delete productVariants            # asks first; --yes in a script
```

The links between cards are built in the background: a new relation is `Initializing` until it
is `Active`.

## Destinations

A destination is an API that publishes card entries. It has versions, a version has endpoints,
and an endpoint returns properties of one card. From nothing to a published API:

```bash
occtoo destinations create                         # prompts, or JSON through --file or stdin
occtoo destinations versions create webshop        # first version: access and languages
occtoo destinations endpoints create webshop latest   # prompts: pick a card and its properties
occtoo destinations publish webshop                # waits until the version is live
```

Wherever a version is asked for, `latest` stands for the highest one.

```bash
occtoo destinations list
occtoo destinations show webshop                   # the destination and its versions
occtoo destinations versions show webshop          # settings, endpoints, steps of the latest publish
occtoo destinations versions create webshop        # later versions copy the latest one
occtoo destinations endpoints edit webshop latest products    # tick the properties it returns
occtoo destinations endpoints discard webshop latest products # drop what waits for a publish
occtoo destinations versions delete webshop 1      # asks first; --yes in a script
```

Before a version is published its endpoints change at once. On a published version new content
waits as pending until the next `occtoo destinations publish`.

Search what one endpoint publishes:

```bash
occtoo destinations entries search webshop latest products --sort name --limit 5
occtoo destinations entries search webshop 1 products --output json | jq '.items[].content'
```

## Languages

The languages of the organization, and the default one that card exports use.

```bash
occtoo languages list
occtoo languages set sv --name Swedish             # adds the language, or renames it
occtoo languages set en --default
occtoo languages remove sv                         # asks first; --yes in a script
```

The API replaces the whole list at once, so `set` and `remove` read it, change it and send it
back. `occtoo languages replace` takes the whole list as JSON.

## Media

Upload files into a media source. A folder is uploaded with everything in it, into folders of
the same names below the destination. The entry key of a file is its name without the extension,
so `sku-123.jpg` becomes the entry `sku-123`.

```bash
occtoo media upload hero.jpg --to productImages
occtoo media upload *.jpg --to productImages/campaigns/spring
occtoo media upload ./photos --to productImages --dry-run     # show the plan, change nothing
occtoo media upload ./photos                    # in a terminal: pick the source and folder
occtoo media show productImages hero            # state and public address
occtoo media delete productImages hero          # asks first; --yes in a script
```

Uploading again is safe: a file whose name and size match what is stored is skipped, a changed one
replaces what is there, and a run that failed halfway continues. Folders the source does not have
are created; `--flatten` puts every file into one folder instead.

Files get their properties, and optionally their entry keys, from a metadata file: CSV or Excel,
with a row per file. `media manifest` writes one to fill, by hand, in a spreadsheet or by a script:

```bash
occtoo media manifest ./photos --to productImages --languages en,sv > photos.csv
occtoo media upload ./photos --to productImages --metadata photos.csv --dry-run
occtoo media upload ./photos --to productImages --metadata photos.csv
occtoo media upload ./photos --to productImages --set photographer="Ann Lee"   # the same for every file
```

```csv
file,key,title(en),title(sv),photographer,tags
shoes/front.jpg,sku-1-front,Front view,Framifrån,Ann Lee,shoe|summer
hero.jpg,,Spring hero,,,campaign
```

`file` names a file by its name or as much of its path as tells it apart. The other columns are
properties of the source, named and read as in `occtoo sources import`. An empty cell leaves a
value as it is, a row wins over `--set`, and `--set title=` clears a property. Everything is
checked before the first file is sent. A file that is already stored is not sent again, but still
gets its properties.

Convert an image with stored presets or with parameters, and save the result next to it:

```bash
occtoo media convert hero.jpg --preset web-large --preset thumbnail
occtoo media convert hero.jpg --size 1200 --format webp --quality 80 --metadata none
occtoo media convert packshot.png --mode fill-background --padding 10 --trim --minimum-size 1200 \
  --format png --quality 100 --color-profile srgb
occtoo media presets list
occtoo media presets create                     # prompts, or JSON through --file or stdin
```

## Events

Watch events live. The stream reconnects by itself and continues after the last event it showed.

```bash
occtoo events subscribe
occtoo events subscribe --filter 'type eq "source.updated" and sourceId eq "products"'
occtoo events subscribe --output json | jq .data     # one JSON document per line
```

Read what already happened, oldest first, and find out what there is to filter on:

```bash
occtoo events list --limit 20
occtoo events list --after <SEQUENCE>                # continue after the last event of a run
occtoo events metadata                               # how many events, and where they start and end
occtoo events types                                  # the event types, and what a filter can compare
occtoo events schema source.updated                  # JSON Schema of the payload
```

An event destination receives the events that match its filter: a webhook, an Azure Storage
queue, an Azure Service Bus, or a durable consumer your own workers take events from. A
destination is named by its id or its name.

```bash
occtoo events destinations list
occtoo events destinations create                    # prompts, or JSON through --file or stdin
occtoo events destinations verify "Orders hook"      # a webhook delivers nothing until verified
occtoo events destinations deliveries "Orders hook" --failed   # what did not arrive, and why
occtoo events destinations pause "Orders hook"       # and: resume, edit, show, delete
```

The signing secret of a webhook is printed once, when it is created. A connection string is a
secret: it is asked for without echo, or comes in the JSON, never as a flag.

A durable consumer hands out events in batches that have to be acknowledged:

```bash
occtoo events destinations pull <DESTINATION> --ack           # print the next batch and acknowledge it
occtoo events destinations pull <DESTINATION> --output json   # or take it, handle it, and then:
occtoo events destinations ack <DESTINATION> <LEASE> <GENERATION>
```

## Demo data

Fill an organization with realistic data to try Occtoo out. A profile is a
kind of customer: `ecommerce` has products, variants, prices and stock, `marketing` has customers,
campaigns and orders. Every source id starts with `demo`, and the entries are the same on every
run, so seeding again overwrites instead of duplicating.

```bash
occtoo demo list                                    # profiles, their sources and properties
occtoo demo seed                                    # pick a profile, choose entries per source
echo '{"entries": {"demoProducts": 50}}' | occtoo demo seed ecommerce
occtoo demo cleanup                                 # delete the demo sources and their entries
occtoo demo cleanup ecommerce --yes                 # one profile, without asking
```

`seed` and `cleanup` touch only what `seed` created: a source with one of those ids that holds
something else is left alone. `cleanup` removes the entries of a source, waits until they are
gone and then deletes the source; the API refuses to delete a source that a card definition uses.

## Shell completion

```bash
occtoo completions zsh > ~/.zfunc/_occtoo    # also: bash, fish, powershell, elvish
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md).
