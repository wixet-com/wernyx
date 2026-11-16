-- No crea ni vincula usuarios automáticamente. Las filas existentes quedan sin vínculo.
BEGIN;
ALTER TABLE users ADD COLUMN email VARCHAR(320);
ALTER TABLE users ADD COLUMN auth_issuer TEXT;
ALTER TABLE users ADD COLUMN auth_subject TEXT;
ALTER TABLE users ADD CONSTRAINT users_auth_identity_unique UNIQUE (auth_issuer, auth_subject);
ALTER TABLE users ADD CONSTRAINT users_auth_identity_check CHECK (
    (auth_issuer IS NULL AND auth_subject IS NULL)
    OR (auth_issuer IS NOT NULL AND auth_subject IS NOT NULL AND email IS NOT NULL
        AND length(auth_issuer) BETWEEN 1 AND 2048 AND length(auth_subject) BETWEEN 1 AND 512
        AND length(email) > 0)
);
COMMIT;
