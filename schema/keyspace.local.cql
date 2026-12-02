-- Local development keyspace: one node, replication factor 1.
-- Production uses keyspace.prod.cql (RF 3). Tables live in V001__init.cql and later migrations.
-- Tablets are off because counter tables (field_counters) need vnode-based keyspaces
-- on ScyllaDB versions without tablet counter support. Revisit when upgrading.
CREATE KEYSPACE IF NOT EXISTS farm
  WITH replication = {'class': 'NetworkTopologyStrategy', 'datacenter1': 1}
  AND tablets = {'enabled': false};
