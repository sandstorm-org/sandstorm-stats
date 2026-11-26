-- $prefix is empty for persistent tables or temp.rebuild_ for reconciliation.
CREATE TABLE $prefixtotals (
    day TEXT NOT NULL CHECK(length(day)=10 AND date(day,'+0 days') IS NOT NULL AND date(day,'+0 days')=day),
    window TEXT NOT NULL CHECK(window IN ('daily','weekly','monthly','forever')),
    reports INTEGER NOT NULL CHECK(reports >= 0),
    users INTEGER NOT NULL CHECK(users >= 0),
    grains INTEGER NOT NULL CHECK(grains >= 0),
    demos INTEGER NOT NULL CHECK(demos >= 0),
    app_demos INTEGER NOT NULL CHECK(app_demos >= 0),
    PRIMARY KEY(day,window)
) STRICT, WITHOUT ROWID;
CREATE TABLE $prefixreporting_servers (
    day TEXT NOT NULL CHECK(length(day)=10 AND date(day,'+0 days') IS NOT NULL AND date(day,'+0 days')=day),
    server_id TEXT NOT NULL CHECK(length(server_id) BETWEEN 1 AND 128 AND server_id NOT GLOB '*[^A-Za-z0-9_.:-]*'),
    reports INTEGER NOT NULL CHECK(reports > 0),
    PRIMARY KEY(day,server_id)
) STRICT, WITHOUT ROWID;
CREATE TABLE $prefixapps (
    day TEXT NOT NULL CHECK(length(day)=10 AND date(day,'+0 days') IS NOT NULL AND date(day,'+0 days')=day),
    window TEXT NOT NULL CHECK(window IN ('daily','weekly','monthly','forever')),
    app_id TEXT NOT NULL CHECK(length(app_id) BETWEEN 1 AND 128),
    reports INTEGER NOT NULL CHECK(reports >= 0),
    grains INTEGER NOT NULL CHECK(grains >= 0),
    owners INTEGER NOT NULL CHECK(owners >= 0),
    shared INTEGER NOT NULL CHECK(shared >= 0),
    demos INTEGER NOT NULL CHECK(demos >= 0),
    deleted INTEGER NOT NULL CHECK(deleted >= 0),
    demoed INTEGER NOT NULL CHECK(demoed >= 0),
    PRIMARY KEY(day,window,app_id)
) STRICT, WITHOUT ROWID;
