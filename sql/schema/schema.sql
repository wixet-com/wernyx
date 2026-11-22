-- Estado deseado completo del esquema. No hay migraciones: los cambios se aplican
-- con pg-schema-diff (ver docs/ai/database-schema.md). DDL plano, sin metacomandos de psql.

-- Trigramas para filtros «contiene» en tablas globales (wx_api::guides::pagination).
-- En `public` y con el operador cualificado: así no depende del search_path.
CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA public;

CREATE TABLE users (
    id UUID PRIMARY KEY DEFAULT uuidv7(),
    first_name VARCHAR(100) NOT NULL,
    last_name VARCHAR(100) NOT NULL,
    email VARCHAR(320),
    auth_issuer TEXT,
    auth_subject TEXT,
    CONSTRAINT users_auth_identity_unique UNIQUE (auth_issuer, auth_subject),
    CONSTRAINT users_auth_identity_check CHECK (
        (auth_issuer IS NULL AND auth_subject IS NULL)
        OR (auth_issuer IS NOT NULL AND auth_subject IS NOT NULL AND email IS NOT NULL
            AND length(auth_issuer) BETWEEN 1 AND 2048 AND length(auth_subject) BETWEEN 1 AND 512
            AND length(email) > 0)
    )
);

CREATE INDEX users_first_name_id_idx ON users (first_name, id);
CREATE INDEX users_last_name_id_idx ON users (last_name, id);
-- Respaldo de la búsqueda híbrida: una sola expresión con todos los campos buscables, para
-- que un filtro vacío ('%') no obligue a recorrer el índice entero.
CREATE INDEX users_search_trgm_idx ON users
    USING gin ((first_name || ' ' || last_name) public.gin_trgm_ops);

CREATE TABLE products (
    id UUID PRIMARY KEY DEFAULT uuidv7(),
    user_id UUID NOT NULL,
    name VARCHAR(100) NOT NULL,
    description VARCHAR(2000) NOT NULL,
    -- Nombre explícito: el adaptador de usuarios lo traduce a UserDeletion::HasProducts.
    CONSTRAINT products_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT
);

CREATE INDEX products_user_id_id_idx ON products (user_id, id);
CREATE INDEX products_user_id_name_id_idx ON products (user_id, name, id);
