"""Nested Git records that recursive deletion of a workspace would strand or destroy."""

import os
from pathlib import Path
import stat

from slopmeister.errors import SlopmeisterError
from slopmeister.removal import (
    GITLINK,
    databases,
    git,
    git_index,
    hidden_changes,
    listed,
    local_only,
    named_refs,
    own_filter,
    submodule_database,
    unlinked_submodules,
)

# Each `ls-files --debug` entry has five stat lines, and the index keeps 32 bits of each value.
INDEX_DEBUG_LINES = 5
STAT_MASK = 0xFFFFFFFF
NANOSECONDS = 10**9


def nested(
    path: Path,
    checked: frozenset[Path] = frozenset(),
    force: bool = False,
    pruned: frozenset[Path] = frozenset(),
) -> None:
    """A child linked worktree owns a separate record that recursive deletion would strand.
    The companion check has already checked each `checked` tree, and `pruned` names recorded
    companions whose stale link --force confirmed, whose files the walk still checks."""
    top = path / ".git"
    # Removal also deletes the workspace's own Git metadata with its submodule databases, which
    # stay there after a submodule's deinit and may register a worktree outside.
    link = top.read_text().strip() if top.is_file() and not top.is_symlink() else ""
    linked = link.startswith("gitdir: ")
    metadata = (path / link.removeprefix("gitdir: ")).resolve() if linked else None
    if metadata:
        _refuse_outside(metadata, path, whole=True)
    # --force confirms the loss of tracked edits in the workspace's own submodules.
    own = force and linked
    gitlinks = _gitlinks(path) if own else frozenset()
    # A registered submodule's database goes with it, where its .git link points.
    owned = {folder: submodule_database(folder) for folder in gitlinks}
    separate, pointed = _metadata_checkouts(metadata, path), set()
    deleted = (path, metadata) if metadata else (path,)
    for directory, names, files in os.walk(path):
        here = Path(directory)
        if ".git" in names and here != path:
            # The walk skips a nested .git folder, whose databases may serve a checkout outside
            # like those in the workspace's own metadata.
            _refuse_outside(here / ".git", path, whole=True)
            inner = (here / ".git").resolve()
            separate += [found for found in _metadata_checkouts(inner, here) if found != inner]
        # A bare repository keeps its database under any folder name, the workspace's own too,
        # and its worktree registrations count also where it lost its HEAD file.
        if "objects" in names and ("HEAD" in files or "worktrees" in names):
            _refuse_outside(here, path)
        separate += _separate(here, names, files, path, owned)
        names[:] = [name for name in names if name != ".git" and here / name not in checked]
        if here != path and here not in pruned and ".git" in files:
            pointed.add(_linked(here / ".git", path, here in owned, deleted))
    # A database made with --separate-git-dir records no checkout, only the checkout's .git link
    # names it, so one in the workspace or its Git metadata that no link in the workspace names and
    # no folder around it serves may serve a checkout outside.
    if unclaimed := [database for database in separate if database not in pointed]:
        raise SlopmeisterError(
            f"nested Git database {unclaimed[0]} may serve a checkout outside, remove it separately"
        )


def _gitlinks(path: Path) -> frozenset[Path]:
    """The workspace's own registered submodule folders, and those each of them registers,
    empty where Git cannot list them."""
    try:
        listing = git(path, "ls-files", "--stage", "-z")
    except SlopmeisterError:
        return frozenset()
    entries = (entry.split("\t", 1) for entry in listing.split("\0") if "\t" in entry)
    found = frozenset(path / name for mode, name in entries if mode.startswith("160000 "))
    # Only a checked-out submodule lists its own.
    return found.union(*(_gitlinks(child) for child in found if _bare(child / ".git") is False))


def _linked(link: Path, path: Path, registered: bool, deleted: tuple[Path, ...]) -> Path | None:
    """The database a nested .git link names, after refusing one that a worktree shares. Under
    --force, only the workspace's registration confirms a submodule, wherever its database lies.
    Removal deletes a database in a deleted folder, with its stash."""
    # A pipe would block the read, and a link can hide what it points at.
    if not stat.S_ISREG(link.lstat().st_mode):
        raise SlopmeisterError(f"nested Git link {link} is not a file, remove it separately")
    value = link.read_text().strip()
    if not value.startswith("gitdir: "):
        raise SlopmeisterError(
            f"nested repository {link.parent} names no readable Git database, "
            "repair or remove it separately"
        )
    metadata = (link.parent / value.removeprefix("gitdir: ")).resolve()
    pointer = metadata / "gitdir"
    linked = pointer.is_file() and (metadata / pointer.read_text().strip()).resolve() == link
    outside = None if linked else _outside(metadata, path)
    if linked or outside:
        raise SlopmeisterError(
            f"nested linked worktree {outside or link.parent}, remove it separately"
        )
    # Removal deletes the checkout's edits, wherever its database lies, and a database Git
    # cannot read hides them.
    if (bare := _bare(metadata)) is None:
        raise SlopmeisterError(
            f"nested repository {link.parent} names no readable Git database, "
            "repair or remove it separately"
        )
    if not bare and _edited(link, metadata, registered):
        raise SlopmeisterError(
            f"nested repository {link.parent} has uncommitted changes, remove it separately"
        )
    if not bare and not registered:
        gone = any(metadata.is_relative_to(folder) for folder in deleted)
        held = _set_aside(metadata) if gone else []
        _keep_set_aside(link.parent, held + _embedded(link.parent, metadata, path))
    return metadata


def _edited(link: Path, metadata: Path, confirmed: bool) -> bool:
    """Whether a tracked file differs from its commit, staged, edited or hidden from status,
    unless confirmed says --force accepted that loss."""
    checkout = link.parent
    where = (f"--git-dir={metadata}", f"--work-tree={checkout}", "--no-optional-locks")
    if filtered := own_filter(Path("/"), *where):
        raise _filter_error(checkout, filtered)
    if confirmed:
        return False
    # A submodule's own files have their own check, but its changed commit belongs to this one.
    status = ("status", "--porcelain", "-z", "--no-renames", "-uno", "--ignore-submodules=dirty")
    # Status skips a tracked file flagged assume-unchanged or skip-worktree, and every file in
    # a submodule folder that lost its Git link.
    return bool(
        git(Path("/"), *where, *status)
        or hidden_changes(checkout, [], {})
        or unlinked_submodules(checkout, *where)
    )


def _set_aside(database: Path) -> list[str]:
    """Work a nested database's status cannot show: its own stash and that of each database
    inside it, such as a backup mirror, and staged work, a stash or a commit on no remote branch
    in its submodule databases. Removal deletes its own commits by design."""
    stash = "for-each-ref", "--format=%(refname)", "refs/stash"
    found = databases(database, whole=True)
    held = [ref for here in found for ref in git(Path("/"), f"--git-dir={here}", *stash).split()]
    return held + local_only(database, "", True)


def _embedded(checkout: Path, database: Path, path: Path) -> list[str]:
    """The same work in each submodule database of the checkout that removal deletes, in the
    submodule folder or where its .git link points, whose commits only the checkout's record."""
    listing = git(Path("/"), f"--git-dir={database}", "ls-files", "--stage", "-z")
    entries = (entry.split("\t", 1) for entry in listing.split("\0") if "\t" in entry)
    inner = [
        (name, submodule_database(checkout / name))
        for mode, name in entries
        if mode.startswith(GITLINK)
    ]
    deleted = [(name, found) for name, found in inner if found and found.is_relative_to(path)]
    return [held for name, found in deleted for held in local_only(found, name)]


def _keep_set_aside(here: Path, held: list[str]) -> None:
    if held:
        raise SlopmeisterError(
            f"nested repository {here} keeps work {listed([held[0]])} on no remote branch, "
            "remove it separately"
        )


def _separate(
    here: Path, names: list[str], files: list[str], path: Path, gitlinks: dict[Path, Path | None]
) -> list[Path]:
    """The non-bare databases at here in workspace path that may serve a checkout elsewhere. A
    registered submodule of the workspace in gitlinks, and its database wherever it lies, keep
    only their filter and readability checks, --force confirmed them."""
    found = []
    database = here / ".git"
    if here != path and ".git" in names:
        bare = _bare(database)
        # A .git folder that Git reads as no repository, such as an empty placeholder, holds
        # nothing to lose, but an index or object store can hold the only copy of staged work.
        if bare is None and any((database / name).exists() for name in ("index", "objects")):
            raise SlopmeisterError(
                f"nested repository {here} names no readable Git database, "
                "repair or remove it separately"
            )
        where = (f"--git-dir={database}", f"--work-tree={here}", "--no-optional-locks")
        if bare is False and here in gitlinks and (filtered := own_filter(Path("/"), *where)):
            raise _filter_error(here, filtered)
        if bare is not None and here not in gitlinks and not _serves(here):
            found.append(database)
        # Its own stash and its submodule databases go with it, also those of a deinitialized
        # submodule, and a registered submodule of the workspace had this check before --force.
        if bare is False and here not in gitlinks:
            _keep_set_aside(here, _set_aside(database) + _embedded(here, database, path))
    if "objects" in names and ({"HEAD", "index", "packed-refs"} & set(files) or "refs" in names):
        bare = _bare(here)
        # Without a readable HEAD, a Git index or a ref, such as a stash, can still hold the only
        # copy of work.
        if bare is None and (("index" in files and git_index(here / "index")) or named_refs(here)):
            raise SlopmeisterError(
                f"nested Git database {here} is unreadable, repair or remove it separately"
            )
        # A bare mirror's stash goes with it like a clone's.
        if bare is not None and here.resolve() not in gitlinks.values():
            _keep_set_aside(here, _set_aside(here))
            found += [] if bare else [here]
    return [database.resolve() for database in found]


def _serves(checkout: Path) -> bool:
    """Whether checkout holds the very files that the index of its .git folder tracks, unchanged."""
    # Files beside a database prove nothing, only the tracked content shows whose checkout it is.
    database = checkout / ".git"
    where = (f"--git-dir={database}", f"--work-tree={checkout}", "--no-optional-locks")
    try:
        if not (database / "index").is_file():
            # Without an index nothing shows whose checkout it is, so only an empty one is free.
            return not git(Path("/"), *where, "rev-list", "--all", "--reflog", "--max-count=1")
        if not (filtered := own_filter(Path("/"), *where)):
            status = ("status", "--porcelain", "-z", "--no-renames", "-uno")
            entries = git(Path("/"), *where, *status, "--ignore-submodules=dirty")
            listing = git(Path("/"), *where, "ls-files", "--debug", "-z")
            # A hard link keeps the recorded file after an atomic save elsewhere, so a staged
            # version may belong to another checkout whatever the folder shows.
            staged = git(
                Path("/"), *where, "diff", "--cached", "--name-only", "-z", "--no-ext-diff"
            )
            # Status skips a tracked file flagged assume-unchanged or skip-worktree, and every
            # file in a submodule folder that lost its Git link.
            hidden = hidden_changes(checkout, [], {}) + unlinked_submodules(checkout, *where)
    except SlopmeisterError:
        return False
    if filtered:
        raise _filter_error(checkout, filtered)
    clean = all(entry[1] == " " for entry in entries.split("\0") if entry)
    return clean and not staged and not hidden and _recorded_here(checkout, listing)


def _filter_error(checkout: Path, filtered: str) -> SlopmeisterError:
    return SlopmeisterError(
        f"nested repository {checkout} names Git filter {filtered}, which removal never runs, "
        "remove it separately"
    )


def _recorded_here(checkout: Path, listing: str) -> bool:
    """Whether a tracked file in checkout is the very file the index recorded, not a copy."""
    # A copy of an outside checkout's file matches its content, but never its device and inode.
    # A hard link, and the removal of one, changes the change time, so a file with one name and
    # the recorded change time has been only this checkout's file since Git recorded it.
    chunks = listing.split("\0")
    name = chunks[0]
    for chunk in chunks[1:]:
        lines = chunk.split("\n", INDEX_DEBUG_LINES)
        if len(lines) <= INDEX_DEBUG_LINES:
            break
        dev, ino = (int(part.split(": ")[1]) & STAT_MASK for part in lines[2].split("\t"))
        seconds, nanoseconds = (int(part) for part in lines[0].split(": ")[1].split(":"))
        try:
            here = (checkout / name).lstat()
        except OSError:
            here = None
        changed = divmod(here.st_ctime_ns, NANOSECONDS) if here else (0, 0)
        if (
            here
            and here.st_nlink == 1
            and (here.st_dev & STAT_MASK, here.st_ino & STAT_MASK) == (dev, ino)
            and (changed[0] & STAT_MASK, changed[1]) == (seconds & STAT_MASK, nanoseconds)
        ):
            return True
        name = lines[INDEX_DEBUG_LINES]
    return False


def _bare(database: Path) -> bool | None:
    """Whether Git reads database as bare, None where Git reads no repository there."""
    try:
        answer = git(Path("/"), f"--git-dir={database}", "rev-parse", "--is-bare-repository")
    except SlopmeisterError:
        return None
    return answer.strip() == "true"


def _metadata_checkouts(metadata: Path | None, path: Path) -> list[Path]:
    """The databases in Git metadata of checkout path that Git does not read as bare and that
    name no checkout of their own, so only a .git link, maybe one outside, says whom they serve.
    Git keeps the databases of the checkout's registered submodules in its modules folder, and a
    submodule's deinit clears the checkout they name. A database below one of them is not one."""
    if metadata is None:
        return []
    own = _declared(metadata, _submodules(path / ".gitmodules"))
    found = []
    for here in databases(metadata, whole=True):
        if here.resolve() in own or _configured(here):
            continue
        # An independent bare database, such as a backup mirror, goes with the metadata and
        # serves no checkout, but its stash can be the only copy.
        if _bare(here) is True:
            _keep_set_aside(here, _set_aside(here))
        else:
            found.append(here.resolve())
    return found


def _declared(database: Path, entries: list[tuple[str, str]]) -> set[Path]:
    """The submodule databases entries name in a database's modules folder, and those the last
    commit of each declares in turn, also after its deinit."""
    found = set()
    for name, _ in dict.fromkeys(entries):
        own = (database / "modules" / name).resolve()
        # A name that leaves the folder declares nothing, and each level lies deeper.
        if database / "modules" not in own.parents:
            continue
        found.add(own)
        found |= _declared(own, _submodules(own))
    return found


def _submodules(source: Path) -> list[tuple[str, str]]:
    """The names and folders a .gitmodules file registers, or for a Git database the file its last
    commit recorded, which a submodule's deinit keeps."""
    if source.name != ".gitmodules":
        where, options = (f"--git-dir={source}",), ("--blob", "HEAD:.gitmodules")
    elif source.is_file() and not source.is_symlink():
        where, options = (), ("--file", str(source))
    else:
        return []
    get = ("-z", "--get-regexp", r"^submodule\..*\.path$")
    try:
        listing = git(Path("/"), *where, "config", *options, *get)
    except SlopmeisterError:
        # Git answers no match like a failure, and then no database counts as the checkout's own.
        return []
    entries = (entry.split("\n", 1) for entry in listing.split("\0") if "\n" in entry)
    return [(key.removeprefix("submodule.").removesuffix(".path"), at) for key, at in entries]


def _configured(common: Path) -> list[Path]:
    """The checkouts that core.worktree names in a database's config files. The setting may sit in
    config.worktree, so both files count whether or not Git reads it."""
    found = []
    for name in ("config", "config.worktree"):
        if not (common / name).is_file():
            continue
        get = ("--file", str(common / name), "--includes", "--default", "", "--get")
        # Git outside the database, whose own setup would enter a missing configured checkout.
        if configured := git(Path("/"), "config", *get, "core.worktree").strip():
            found.append((common / configured).resolve())
    return found


def _refuse_outside(root: Path, path: Path, *, whole: bool = False) -> None:
    # The root is checked even without a full database, a partial copy can still register one.
    for database in dict.fromkeys([root, *databases(root, whole=whole)]):
        if outside := _outside(database, path):
            raise SlopmeisterError(f"nested linked worktree {outside}, remove it separately")


def _outside(common: Path, path: Path) -> Path | None:
    """The first worktree a nested repository registers outside the removed workspace."""
    # A database also serves the one checkout its core.worktree names, which may lie outside.
    for checkout in _configured(common):
        if not checkout.is_relative_to(path):
            return checkout
    registrations = common / "worktrees"
    # Reads raise on an unreadable registration, so an unseen outside worktree refuses removal.
    for entry in registrations.iterdir() if registrations.exists() else ():
        registration = entry / "gitdir"
        if not stat.S_ISREG(registration.lstat().st_mode):
            raise SlopmeisterError(
                f"nested Git registration {registration} is not a file, remove it separately"
            )
        pointer = (entry / registration.read_text().strip()).resolve()
        if not pointer.is_relative_to(path):
            return pointer.parent
    return None
