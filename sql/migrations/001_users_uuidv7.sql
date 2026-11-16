-- Requiere PostgreSQL 18 o superior.
-- Los IDs numéricos existentes se sustituyen por UUIDv7 nuevos.
-- Esta migración corresponde al esquema actual, sin claves foráneas a users.
-- Si existen referencias externas o claves foráneas, preparar primero un mapa
-- de IDs antiguos/nuevos y una migración coordinada de dichas referencias.
BEGIN;

ALTER TABLE users ALTER COLUMN id DROP DEFAULT;
ALTER TABLE users ALTER COLUMN id TYPE UUID USING uuidv7();
ALTER TABLE users ALTER COLUMN id SET DEFAULT uuidv7();

COMMIT;
