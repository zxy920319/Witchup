"""Reconcile a synthetic legacy hold against two independent fixture copies."""
import hashlib, sqlite3, tempfile
from pathlib import Path
from contextlib import closing

def sha(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()

def reconcile(db, hold):
    if not hold.is_dir(): return {"volume":"offline"}
    seen={}
    for key,name,expected in db.execute("SELECT id,location,hash FROM vault"):
        assert Path(name).name==name and name not in ("",".","..")
        file=hold/name
        seen[name]=("missing" if not file.exists() else
                    "mismatch" if file.is_symlink() or sha(file)!=expected else "valid")
        if seen[name]=="valid":
            db.execute("INSERT OR IGNORE INTO imported VALUES(?,?)",(key,expected))
    for file in hold.iterdir():
        seen.setdefault(file.name,"orphan")
    return seen

def exercise(root):
    root.mkdir()
    hold=root/".witchup-vault-hold"
    hold.mkdir()
    for name in ("ok","bad","orphan"):
        (hold/name).write_bytes(b"fixture")
    with closing(sqlite3.connect(root/"actions.db")) as db:
        db.executescript("""
        PRAGMA journal_mode=WAL;
        CREATE TABLE vault(id TEXT PRIMARY KEY,t REAL,path TEXT,location TEXT,bytes INT,
            allocated INT,hash TEXT,state TEXT,kind TEXT,source TEXT);
        CREATE TABLE imported(id TEXT PRIMARY KEY,hash TEXT);
        CREATE TABLE history(event TEXT);
        INSERT INTO history VALUES('original'),('revoked');
        """)
        for name in ("ok","bad","missing"):
            db.execute("INSERT INTO vault VALUES(?,1,'restore',?,7,0,?,'held','test','local')",
                (name,name,sha(hold/"ok")))
        db.commit()
        (hold/"bad").write_bytes(b"changed")
        assert reconcile(db,root/"offline")=={"volume":"offline"}
        for _ in range(2):
            assert reconcile(db,hold)==dict(ok="valid",bad="mismatch",missing="missing",orphan="orphan")
        assert db.execute("SELECT count(*) FROM imported").fetchone()==(1,)
        db.rollback()
        assert db.execute("SELECT * FROM history").fetchall()==[("original",),("revoked",)]
        assert db.execute("PRAGMA integrity_check").fetchone()==("ok",)
        path=root/"restore"
        path.write_bytes(b"existing")
        try:
            with path.open("xb") as out: out.write((hold/"ok").read_bytes())
        except FileExistsError: pass
        else: raise AssertionError("overwrote destination")
        assert path.read_bytes()==b"existing"
        target=root/"recovered"
        with target.open("xb") as out: out.write((hold/"ok").read_bytes())
        assert sha(target)==sha(hold/"ok")

if __name__=="__main__":
    with tempfile.TemporaryDirectory() as tmp:
        for copy in ("first","second"): exercise(Path(tmp)/copy)
    print("AV09 two copies reconciled, collision refused, rollback history intact")
