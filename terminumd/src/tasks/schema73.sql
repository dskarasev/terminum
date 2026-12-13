-- SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
-- AC-298. Existing projects never inherit permission from auto_supervisor.
ALTER TABLE projects ADD COLUMN auto_improve INTEGER NOT NULL DEFAULT 0 CHECK(auto_improve IN (0,1));

CREATE TABLE supervisor_experiments (
    project TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    metric TEXT NOT NULL,
    episode INTEGER NOT NULL,
    task TEXT NOT NULL UNIQUE REFERENCES tasks(id) ON DELETE CASCADE,
    baseline REAL NOT NULL,
    goal REAL NOT NULL,
    observed REAL,
    samples INTEGER NOT NULL DEFAULT 0,
    evidence_at INTEGER NOT NULL,
    started INTEGER,
    red_target INTEGER NOT NULL DEFAULT 0,
    creation_event INTEGER NOT NULL,
    candidate TEXT,
    verdict TEXT NOT NULL DEFAULT 'queued',
    PRIMARY KEY(project,metric,episode)
);
