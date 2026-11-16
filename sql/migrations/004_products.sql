-- Aplicar después de las migraciones de users. No elimina productos en cascada.
BEGIN;
CREATE TABLE products (
    id UUID PRIMARY KEY DEFAULT uuidv7(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    name VARCHAR(100) NOT NULL,
    description VARCHAR(2000) NOT NULL
);
CREATE INDEX products_user_id_id_idx ON products (user_id, id);
CREATE INDEX products_user_id_name_id_idx ON products (user_id, name, id);
COMMIT;
