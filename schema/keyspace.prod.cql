-- Production keyspace (NFR-07, NFR-08): replication factor 3 in one datacenter.
-- Replace dc1 with the datacenter name your cluster reports (nodetool status).
CREATE KEYSPACE IF NOT EXISTS farm
  WITH replication = {'class': 'NetworkTopologyStrategy', 'dc1': 3}
  AND tablets = {'enabled': false};
