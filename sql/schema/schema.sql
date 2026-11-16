-- schema.sql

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

CREATE TABLE products (
    id UUID PRIMARY KEY DEFAULT uuidv7(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    name VARCHAR(100) NOT NULL,
    description VARCHAR(2000) NOT NULL
);

CREATE INDEX products_user_id_id_idx ON products (user_id, id);
CREATE INDEX products_user_id_name_id_idx ON products (user_id, name, id);
