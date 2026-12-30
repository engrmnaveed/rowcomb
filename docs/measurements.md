# Measurements

Numbers with their date, their machine and what they don't show. Anything about speed that isn't here is a target.

## Checkpoints by copying

*December 26, 2026. PostgreSQL 17.12 in a container with 4 GB of memory, on a MacBook with an Apple M5 Pro and macOS 27.2. The container ran in Docker's virtual machine, beside other containers that were mostly idle. [The code](../experiments/checkpoints) is thrown away after this and is only kept so that the numbers can be repeated.*

**The question:** can 1 GB be copied, and put back, each within a minute, without disturbing a running app? **The answer is yes, with room to spare.**

The made-up orchard has 1.0 GB in seven tables: 4.2 million harvests, 1.5 million readings of the weather, 60,000 reports with long texts, a table without a key, and one with 15 unusual types. Its indexes are included in the 1.0 GB.

| | Limit | Two processors, 4 runs | Half a processor, 1 run |
|---|---|---|---|
| First copy, over two connections | 60 s | 2.5 to 2.8 s | 6.7 s |
| Everything put back, and compared with the copy | 60 s | 9.2 to 10.7 s | 19.4 s |
| Everything put back while the indexes stay in place | 60 s | 46.7 s, 1 run | |
| Is anything new since the copy? | 2 s | 0.24 to 0.29 s | 0.5 s |
| The same with fingerprints that the server works out | 2 s | 2.0 to 2.3 s | 7.2 s |
| What exactly changed among 4.2 million rows, with 44,000 differences | 2 s for a million | 1.2 to 1.5 s, 3 runs | 2.1 s |
| Only what changed put back, 43,000 rows | | 0.6 to 0.7 s | 1.3 s |
| The slowest write of a busy app during a copy | 1 s | 11 to 13 ms | 152 ms |
| Space for the copy | | 204 MB | |

After everything was put back, the server's own fingerprint of every table was the same as before.

**What we learned**

- **The server knows which rows are new.** PostgreSQL keeps with every row the number of the transaction that wrote it. Asking for the rows written since the copy is eight times faster than fingerprints
- **Indexes are made again after the rows are back,** not kept up to date row by row. That is more than four times faster
- **Half of the app's writes took about 7 instead of 1.5 milliseconds** during the copy, which lasts a few seconds

**What this doesn't show**

- An old computer. Only the server was slowed down, and the program that made the copies always ran on a fast processor
- Databases much larger than 1 GB, or with thousands of tables
- MySQL, SQLite and Redis, which don't keep such a number with each row
- A server that is replaced by another. Its transaction numbers start again, so rows that are new could look old. Rowcomb has to compare the server's and the database's identity first. A login without special rights may read both, which was tried

## Finding a project's databases

*December 26 and 30, 2026, on macOS 27.2.*

**The question:** does `rowcomb list` name the right databases in 9 of 10 projects? **No, not at its first try.** Over all sets it was 55 of 88, not quite two of three.

Eight sets of public projects were picked before looking at any result. Each was set up as its own guide says, mostly by copying its example settings. The truth was written down first, from reading the settings by hand. After each set the causes of its misses were fixed, so only the first try on a new set counts.

| Set | Right at the first try | What was missed |
|---|---|---|
| 1 | 7 of 10 | Defaults of variables that aren't set, compose overrides, the folder of Django's paths |
| 2 | 8 of 10 | SQLite that is chosen by a setting |
| 3 | 8 of 10 | A variable inside of a path, a Spring file with a name of its own |
| 4 | 5 of 10 | Defaults that only stand in program code, Microsoft's image, several databases in one Django file |
| 5 | 8 of 9 | Settings that Django takes from a second file of the project. One clone was empty and doesn't count |
| 6 | 5 of 10 | Settings files of a project's own, Hjson, names such as `EXAMPLES_DB`. And three times something was listed that is no database of the project |
| 7 | 3 of 10 | Tests read as settings, Sentry's settings, Rails with a file for each adapter, and databases that no file names |
| 8 | 11 of 19 | SQLite files whose path only the code puts together, a settings file with the name of the project, a server in a container on a port of its own, tests inside of Rust files, and a name that Phoenix completes |

**In two of the 69 projects, production was called local,** and it took until the last set to notice. Fizzy's settings take the host of the production database from a variable. Nobody had set it, and Rowcomb read that as "no host", which means this computer. Zammad's settings name no host for production at all. 0.2.1 and older do so in every project like these, and their guard lets a command through that destroys such a database. Since 0.3.0 both are unclear, and what is unclear counts as production.

After the fix, both versions listed all projects again. Only these two are judged more strictly, and nothing is judged more kindly. Then 26 made-up projects of different frameworks got a production host that only an unset variable knows: 0.2.1 called 9 of them local, and 0.3.0 none.

**Sets 6 and 7 are harder.** They are large products and servers for running oneself, and for them somebody else wrote the truth: a fresh agent, who neither saw Rowcomb's code nor its answers. Five of those 20 name no database in any setting, because they make a SQLite file when they start for the first time. Four of these are found as soon as the file is there. The fifth lies in the user's own folder, and Rowcomb never looks there.

After the causes were fixed, 18 of the 20 show the databases that they need, once they have been started. That number proves little, because the readers know these projects by now.

**Set 8 shows that a wider reader didn't help with new projects.** Before it, a reader for code of many languages was added. It understands 87 of 87 made-up setups, one for each usual way to write settings down, and 0.3.0 understood 27 of them. In the 70 projects of the sets before, including the empty clone, it finds 39 more addresses. But in projects that nobody had looked at, it was right in 11 of 19, and so was 0.3.0. In 10 projects both were right. In `docs`, 0.3.0 missed names that the new reader has, and in AlexClaw the new reader took half a name for a whole one. Whoever writes the setups and the reader only sees what they already know.

The set was picked by a rule: for each of ten ways to build an application, GitHub's project with the most stars and the one with the most stars below 500. One of the 20 was left out before any result was known, because its licence doesn't allow this use, and one has no database, which counts as right. After the causes were fixed, 14 of the 19 are right. Again, that proves little.

**A second fault was found on the way,** and it is in 0.3.0. If only the project's code knows the place, 0.3.0 often takes the database for one on this computer, and its guard lets a command through that destroys it. In six rounds, two independent reviews wrote made-up projects that leave such a doubt, or none, and asked 965 times about commands that destroy a database, without running any. 0.3.0 let 697 through, and now it is 176. In about 60 of these everything is on this computer, so that is right. In most of the others, the code puts the place together in a way that Rowcomb doesn't follow: a function that gives back all settings, a loop over names, a file that includes another one.

**What the reviews missed, chance found.** The last rounds came right before the release, and each found commands that an older version refused and the new one would have let through. So a program now mixes these projects: it swaps near and far addresses, puts the files of two projects together, and sets variables in front of commands. Then it asks 0.3.0 and the new version. In the last run of 12,000 mixtures, 0.3.0 let 8,340 through, and now it is 3,117. We looked at each kind of mixture that is allowed now and that 0.3.0 refused, and in all of them the settings name this computer. Most are an `.envrc` that 0.3.0 didn't read.

**The strictness costs little.** In 89 projects, 75 usual commands that destroy a database were asked about. Five are refused now that 0.3.0 allowed, because only code says where the database is. One is allowed that 0.3.0 refused, and there the settings name this computer. 8 databases in 2 projects were called local before and have no label any more, and so has the one of a small tutorial in set 8. Their owners would have to say it once. Finding the databases takes about a tenth longer in the middle project, 37 instead of 34 milliseconds on a busy Mac, and two to three times as long in the largest one, up to 0.9 seconds.

**What this doesn't show**

- Projects with a real production address, because public ones don't have any. The same readers handle `.env.production` and its relatives
- What a missed database means for the guard: a command whose target can't be told is only refused if production is known to be in reach, or if the command asks for production itself, as `RAILS_ENV=production` does

The sets were: saas-starter, documenso, umami, spring-petclinic, mastodon, BookStack, bakerydemo, full-stack-fastapi-template, CleanArchitecture and outline. Then forem, saleor, kutt, hoppscotch, jhipster-sample-app, chatwoot, monica, node-express-realworld-example-app, dub and formbricks. Then cal.diy, firefly-iii, pixelfed, lobsters, thingsboard-edge, healthchecks, zammad, directus, trigger.dev and linkwarden. Then maybe, wger, twenty, akaunting, paperless-ngx, once-campfire, Bitwarden's server, nango, fineract and memos. Then redmine, snipe-it, keycloak-quickstarts, langfuse, openfoodnetwork, netbox, eShopOnWeb, koel and Payload's website. Then gitea, listmonk, Plausible's analytics, Ghost, wordpress-develop, discourse, superset, lemmy, medusa-starter-default and typebot.io. Then n8n, mattermost, immich, nocodb, miniflux, vaultwarden, Sentry's self-hosted, appsmith, dify and fizzy. Last coolify, larasend, docs, statlite, blackcandy, lewsnetter, grimmory, urlaubsverwaltung, appwrite, QuickVoice, MDN's express-locallibrary-tutorial, operational.co, ResumeForge, photoprism, local-content-share, bonfire-app, AlexClaw, cc-our-story and papyra.

## A large table on the page

*December 27, 2026, on a Mac with Apple's processor. PostgreSQL 17 in Docker with 1 GB of memory. Each number is a single request, taken once*

A table of ten million rows, 712 MB with its key:

| What | Time |
|---|---|
| The first 200 rows, with a new connection | 73 ms |
| The next 200, after row 1,000, 5 million and 10 million | 13, 9 and 9 ms |
| The last 200 | 13 ms |
| The first 200, sorted by a column without an index | 267 ms |

The page's server took 7 MB of memory before and 9 MB afterwards. What the browser needs wasn't measured. The page keeps at most 5,000 rows and draws only those in view.

## SQLite with a million rows

*December 27, 2026, on the same Mac, while it was busy with other things. A file of 46 MB with one table of a million rows and an index. The whole command, taken once or twice*

| What | Time |
|---|---|
| A checkpoint | 0.3 s |
| Seeing that nothing changed | 0.02 s |
| Finding a few changed rows | 1.0 to 1.4 s |

## DuckDB with a million rows

*December 30, 2026, on the same Mac, with DuckDB 2.0.1. A file of 31 MB with one table of a million rows and six columns. The whole command, three times*

| What | Time |
|---|---|
| The first rows, and rows from the middle | 0.08 s |
| A question over all rows | 0.04 s |
| A checkpoint | 0.7 s |
| Seeing that nothing changed | 0.04 s |
| Finding 15 changed rows | 1.8 to 1.9 s |
| All rows to a CSV file | 0.9 s |

The very first command after DuckDB was fetched took 0.9 seconds, because macOS looks at a new program once.

## MongoDB with a million documents

*December 27, 2026, on the same Mac. MongoDB 8.0 alone, in Docker with 1 GB of memory. A collection of a million small documents, 123 MB. The whole command, taken once or twice*

| What | Time |
|---|---|
| 200 documents from the start, and 200 after number 999,000 | 0.04 and 0.05 s |
| A checkpoint | 2.0 s |
| Seeing that nothing changed | 2.5 s |
| Finding three changed documents | 5.7 s |

It is slower than the others because every document is read each time, twice if something changed.

## How often the guard is right

*December 27, 2026. Only the text of the commands was judged, and none was run. The projects are made up*

| Commands | As expected | Otherwise |
|---|---|---|
| 422 that an independent reviewer wrote to get past the guard, or to see harmless work stopped | 403 | 19 |
| 98 from everyday work, in a project where production is in reach | 98 | 0 |
| 760 combinations of a way to destroy, its surroundings, and a target | 760 | 0 |

Of the 19:

- **Four are gaps.** A console through Capistrano, an unusual call in Django, and two login helpers that bring settings of their own
- **Five would have destroyed nothing,** because the file or the script that they name isn't there, or because they lead to this computer after all
- **Seven were stopped to be safe,** because the guard couldn't tell where they lead or what they hold
- **Three ran, and the guard couldn't name the local database,** so there was no checkpoint. All of them are WordPress, whose settings Rowcomb doesn't read

**What this doesn't show:** how it does with the commands of real people's agents. A reviewer who looks for gaps finds other ones than a day of work does.
