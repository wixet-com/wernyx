-- Aplicar después de 001_users_uuidv7.sql.
BEGIN;
CREATE INDEX IF NOT EXISTS users_first_name_id_idx ON users (first_name, id);
CREATE INDEX IF NOT EXISTS users_last_name_id_idx ON users (last_name, id);
COMMIT;
