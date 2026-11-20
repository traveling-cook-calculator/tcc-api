FROM gcr.io/distroless/static-debian12

COPY tcc_api /usr/local/bin/tcc_api
# Mail templates are read at startup (EMAIL_TEMPLATES_DIR). The service refuses
# to start if they are missing or broken.
COPY email_templates /usr/local/share/tcc-api/email_templates

# Secure by default: the image runs in production mode. That mode refuses to
# start without explicit database, auth server, CORS origin and SMTP settings
# and refuses unsafe switches (see README, "Configuration"). For a local run
# pass -e APP_ENV=development.
ENV APP_ENV=production \
    EMAIL_TEMPLATES_DIR=/usr/local/share/tcc-api/email_templates

USER nonroot:nonroot

EXPOSE 3000

ENTRYPOINT ["/usr/local/bin/tcc_api"]
