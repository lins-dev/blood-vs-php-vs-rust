FROM php:8.4-cli-bookworm

RUN apt-get update && apt-get install -y --no-install-recommends \
    unzip \
    git \
    && docker-php-ext-install opcache \
    && rm -rf /var/lib/apt/lists/*

COPY --from=composer:2 /usr/bin/composer /usr/bin/composer

RUN { \
    echo 'opcache.enable=1'; \
    echo 'opcache.enable_cli=1'; \
    echo 'opcache.jit=tracing'; \
    echo 'opcache.jit_buffer_size=64M'; \
    echo 'memory_limit=512M'; \
} > /usr/local/etc/php/conf.d/opcache-bench.ini

WORKDIR /app
COPY composer.json ./
RUN composer install --no-dev --optimize-autoloader --no-interaction

COPY index.php ./

ENV PHP_CLI_SERVER_WORKERS=8
EXPOSE 8003
CMD ["php", "-S", "0.0.0.0:8003", "/app/index.php"]
