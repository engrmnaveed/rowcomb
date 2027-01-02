# Decisions

Decisions that would be expensive to take back, or that someone will ask about later. Newest first. An entry is never rewritten: when we change our mind, a new one says so and names the old one.

An entry needs four things: what was decided, why, what it costs, and what would make us think again.

## 20. Releases also go to crates.io, in seven parts

*January 2, 2027*

**Decided:** from the release after 0.3.1 on, every version also goes to crates.io, as `rowcomb` and the six crates it is made of. GitHub publishes them after the release itself is out, with a token that only tags of a version can use.

**Why:** the owner wants it, and Hexcomb is there too. People with Rust look there first, and processors without a ready-made version get a shorter command. crates.io takes no crate whose parts aren't there as well, so all seven have to go.

**It costs:** a version there can never be replaced or deleted, only marked as not to be used. The six parts are visible to everybody, but they are made for Rowcomb and promise nothing to others: each version only fits the others of the same number. And the list of agents exists twice, because a package has only its own folder. A test compares the two.

**Think again if** somebody builds on one of the parts and is hurt by our changes.

## 19. What only a program's code says is never called local

*December 30, 2026*

**Decided:** a database that is named only in the project's own code is listed without a label, also if the code says `localhost`. It counts as local as soon as settings, a command or the user say so.

**Why:** code can change a place while it runs, and no reader can know all the ways. We closed one after the other, and an independent review found new ones each time. A database elsewhere that is called local is the one mistake that costs data. One that is ours and has no label costs one command.

**It costs:** in small projects without an `.env`, a coding agent is refused when it wants to drop a table on the user's own computer, and the page offers no checkpoints and no editing there, until the user has said once in a terminal: `rowcomb label orchard development`. That would be so in 3 of 89 public projects.

**Think again if** people without an `.env` or a compose file turn out to be many, or if they start to label everything local without looking.

## 18. DuckDB is an add-on, and its own program does the work

*December 30, 2026*

**Decided:** Rowcomb doesn't contain DuckDB. When somebody opens such a file for the first time, it offers to fetch the program of DuckDB's makers, and asks it through pipes. The sums of all its packages are part of Rowcomb.

**Why:** DuckDB is an engine and not a server that one could talk to, so whoever wants to read its files needs all of it. That is four times Rowcomb's own package, and most people never need it. Its program comes ready for every system, and its own switches keep a question from writing and from other files better than anything that we could build around it.

**It costs:** one request over the network, after a yes. A new version of DuckDB's files needs a new version of Rowcomb. And each request starts a program, which takes about 20 milliseconds.

**Think again if** its makers stop publishing the program for one of our systems, or if many people open DuckDB files first of all.

## 17. Steps 7 to 9 come before ten people have used it

*December 29, 2026*

**Decided:** the small gaps in the basics, the plans of questions, the families that are still missing, bringing data in, changing structure by forms, and comparing two databases are built now, and go out together as 0.3.0. This changes the end of decision 3 and of the steps, which waited for ten developers outside the project.

**Why:** the owner decided it after trying the page. Whoever tries a database client and misses something basic goes back to the old one, and then can't tell us anything about the memory either.

**It costs:** we choose the order without knowing what those ten people would have asked for, and there is more to keep in order from now on. What must be proven stays the same: each piece has its proof [on the roadmap](roadmap.md), and is rethought if it fails.

**Think again if** a piece turns out to need much more than its proof is worth. Then it is left out of 0.3.0, and the roadmap says so.

## 16. A filter is written in the database's own language

*December 27, 2026*

**Decided:** the page filters rows with a condition as the database itself has it: what stands behind `where` in SQL, `{kind: "Apple"}` for MongoDB, `cache:*` for Redis. There is no language of our own, and no form with a line for each condition. Such a condition goes through the same protection as a question, never through the way that Rowcomb uses for its own reading.

**Why:** whoever has a database open knows its language, or is learning it. It has no limits that we would have to lift one by one, and a condition can go into a question or into code as it stands. For everybody else the right-click menu on a value writes the condition, and shows it.

**It costs:** a wrong condition answers with the words of the database. Names and values have to be written rightly for each family.

**Think again if** people who don't write SQL use Rowcomb, and the menu isn't enough for them.

## 15. It installs like Hexcomb, and knows the agents from a list

*December 27, 2026*

**Decided:** Rowcomb is installed, updated and removed like its sister: one command at `16xlabs.com`, the short name `rwc`, and a question whether to add the plugin to Claude or Codex. Removing it takes the plugin out again. What Rowcomb has to know about each agent stands in `plugins/agents.json`, and the program itself still names none.

**Why:** the owner wants the same experience for both products. Without its plugin, Rowcomb guards nothing, and three commands to add it are three chances to give up.

**It costs:** one more part that may start another program, which is the agent's own command for plugins, and only after a yes. The library that hears a single key brings a few small packages along. When an agent moves its command or its settings, the list has to follow.

**Think again if** agents get one common way to add a plugin.

## 14. MongoDB is built in, and comes before the first release

*December 27, 2026*

**Decided:** Rowcomb speaks MongoDB's protocol itself, as it does for MySQL and Redis. It was planned as a part that is downloaded, after ten people have used the first release.

**Why:** the owner wants it in the first release, and many projects with a coding agent use it. What speaks for downloading is size, and our own reader adds about 0.4 MB. The usual driver would also start its own connections in the background and choose servers by itself, and Rowcomb has to know at each moment which server it writes to.

**It costs:** about 3,400 lines that we maintain, and what the usual driver knows about hosting companies has to be built when it is needed. Addresses that begin with `mongodb+srv` are the first of it.

**Think again if** keeping up with new versions of MongoDB takes more than a few days each year.

## 13. The logo is four cells of a honeycomb

*December 27, 2026*

**Decided:** the mark is four separate cells in two rows, and one of them is honey. [The brand](brand.md) says how it is used. The comb in the name is a honeycomb.

**Why:** a honeycomb is cells that stand in rows and keep what was put into them, and so is a table. The honey cell is the one that has changed and waits for you, which is what honey means everywhere in the application.

**It costs:** groups of hexagons are common in logos, so this one is easier to mistake for another than a rarer shape would be. And at 16 pixels it needs a drawing of its own.

**Think again if** people take it for the logo of something else.

## 12. Production is only changed in the user's own terminal

*December 27, 2026*

**Decided:** the page writes to local and development databases, and to nothing else. For staging and production there is `rowcomb change`, which asks a person at a terminal before each statement.

**Why:** the roadmap wanted production to be opened "for one sitting". On the page, an agent that shares it could use that sitting, and our rule is that nothing there changes production. In a terminal, the sitting belongs to whoever types.

**It costs:** cells of a production table can't be changed with a click. Whoever wants that has to write a statement.

**Think again if** there is a check that only a person can pass.

## 11. A certificate must be right, and tunnels go through the user's own ssh

*December 27, 2026*

**Decided:** a server on another computer must prove its name with a certificate, or the user accepts exactly this one certificate in their own terminal. The address can't ask for less. Tunnels are made by the `ssh` that the user already has, one for each connection.

**Why:** PostgreSQL's usual setting encrypts and doesn't check who is at the other end, so somebody in between can read everything, also the password. Asking once for each server is little work. And with their own `ssh`, people keep their keys, names and rules, and Rowcomb never sees them.

**It costs:** a step more on the first day with a hosted database whose maker signs its own certificates. A new connection through `ssh` takes about as long as a login there. And the encryption library brings C code that has to be compiled.

**Think again if** many people give up at that first step.

## 10. Small parts of our own for the page, and the built page in the repository

*December 27, 2026*

**Decided:** the page is TypeScript with Preact, and has a grid of its own. The program serves it with a few hundred lines of its own HTTP, on the parser `httparse`. What the build makes of the page lies in the repository, and the check compares it with its source.

**Why:** the whole page takes 62 KB, and opens in a tenth of a second. A web framework for the server would bring about a hundred packages and an asynchronous runtime, for one user and one page. Because the built page is there, `cargo build` is enough to build Rowcomb, and nobody needs Node.js who doesn't work on the page.

**It costs:** code that others have written before, with faults that others have found before. So the server refuses whatever our own page doesn't send. And two branches that both change the page have to build it again when they meet.

**Think again if** the server has to do more than serve one page to one computer.

## 9. The memory covers whole databases, and asks PostgreSQL which rows are new

*December 26, 2026*

**Decided:** checkpoints are copies of whole tables, as planned. For PostgreSQL, what is new since a checkpoint comes from the transaction number that the server keeps with each row, not from fingerprints. Fingerprints stay for databases that have no such number. When everything is put back, indexes and links are made again afterwards, in the same transaction.

**Why:** [the measurements](measurements.md). A copy of 1 GB takes 3 seconds and putting it back 10, where a minute each was the limit.

**It costs:** a way of its own for PostgreSQL, and a check that the server and the database are still the same ones. If they aren't, the whole table is read.

**Think again if** a real database shows a change that this way misses. The tests look for that with random changes.

## 8. Measure checkpoints before building the guard

*December 26, 2026*

**Decided:** step 2 comes before step 1. If 1 GB can't be copied or put back within a minute, the memory covers only tables that fit into a minute, and the work goes on with that. [The roadmap](roadmap.md) has the pieces. Steps 7 to 9 wait until ten people have used the first release, while steps 5 and 6 don't.

**Why:** the least certain part should fail first, while nothing rests on it. More databases and changing by hand are worth having whatever those ten people say. What comes after them isn't clear yet.

**It costs:** the guard, which other people could try soonest, comes a little later. This changes the order in decision 3.

**Think again if** the first people who try it need something quite different from steps 5 and 6.

## 7. An address on this computer isn't local by itself

*December 26, 2026*

**Decided:** `localhost` alone doesn't earn the label **local**. It also takes a sign that the database really runs here. [The rule](architecture.md#not-everything-on-this-computer-is-local)

**Why:** a tunnel puts a production server on `localhost`. The first design called every such address local without asking, and lets an agent's destructive command run there. That is the exact accident Rowcomb exists to prevent.

**It costs:** a look at who is listening on a port, which differs on each system, and sometimes a question to the user on the first day.

**Think again if** step 1 shows that the check is wrong often enough to annoy people.

## 6. Finished work is merged when every check passes

*December 26, 2026*

**Decided:** every change is a pull request. The maintainer merges it once all checks are green. [The way of working](../CONTRIBUTING.md) lists what needs the owner's yes first.

**Why:** steady progress in small pieces, with a record of each one.

**It costs:** the checks have to be good enough to trust, because no second person looks at every change.

**Think again if** something broken reaches `main` that a reader would have caught.

## 5. Test databases run in throwaway containers

*December 26, 2026*

**Decided:** tests and measurements use real servers in Docker containers, limited to the memory we promise to work with, and removed afterwards.

**Why:** a real database is the referee of our tests. Containers install nothing on anyone's computer and are the same on GitHub's machines.

**It costs:** on a Mac or Windows they run in a virtual machine, so absolute times differ from a server on the bare computer. A measurement always says where it was made.

**Think again if** the times differ too much between runs to decide anything.

## 4. Apache-2.0

*December 26, 2026*

**Decided:** Rowcomb is Apache-2.0.

**Why:** the same as Hexcomb, so code can move between the two. It includes a grant of patents, and companies accept it.

**It costs:** others may build a competing product from it.

**Think again if** the licence keeps people from using or improving Rowcomb. Code that is already out keeps this one either way.

## 3. PostgreSQL first, and the memory before the long list of features

*December 26, 2026*

**Decided:** [the order of the steps](product-direction.md#the-steps). Changing data by hand waits until every change can be rolled back.

**Why:** the memory is what sets Rowcomb apart, and it is also the least certain part. So it is measured second and built third.

**It costs:** people who only want a client miss things for a long time.

**Think again if** step 2 shows that checkpoints are too slow, or step 3 that nobody uses them.

## 2. A local page, and no desktop application

*December 26, 2026*

**Decided:** one program for the command line that serves its interface as a local page. No desktop application, and no interface inside the terminal.

**Why:** wide tables need a real grid. A page works beside an agent's chat and in every browser, and leaves one file to build, sign and install.

**It costs:** no place where every key is ours, a second technology beside Rust, and an open port that must be protected.

**Think again if** step 3 shows that people can't work with the keys that are left. Nothing below `serve` knows about the page, so a window could be added without changing the core.

## 1. A product of its own

*December 25, 2026*

**Decided:** Rowcomb is separate from Hexcomb. Hexcomb shows the SQLite and Excel files in a project, and Rowcomb works with databases. Neither needs the other.

**Why:** a tool for reviewing code stays small only if it doesn't also become a database client.

**It costs:** two products to maintain, and some code that exists twice.
