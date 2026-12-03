# Security policy

diskscope reads disks directly and can write partition tables, so bugs here
can cost people data. Please report anything that could:

- write to a disk or partition when it should not (a guard that can be
  bypassed: mounted, system or busy disks, the dry run, backups);
- damage files during recovery or imaging, or write recovered data back
  onto the disk being rescued;
- run code, crash or hang when reading a crafted or damaged disk, image or
  backup file;
- delete, overwrite or expose files it should not (trash, cleanup, test
  files, reports).

## Reporting

Please **don't open a public issue**. Use GitHub's private reporting
instead: [Report a vulnerability](https://github.com/jerryl-creator/diskscope/security/advisories/new)
(Security tab → Report a vulnerability).

Include what you did, what happened, the version (`diskscope --version`)
and OS, and if you can, a small disk image or steps that reproduce it.

You should get a reply within a week. Once it is fixed, a release goes out
and the advisory is published, crediting you unless you'd rather not be
named.

## Supported versions

Only the latest release gets fixes.
