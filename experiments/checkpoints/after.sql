create index on trees (row_id);
create index on harvests (tree, day);
create index on reports (tree);
analyze;
