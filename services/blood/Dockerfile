FROM blood-lang-base:latest

WORKDIR /app
COPY package.blood package.lock main.blood ./

RUN blood pkg fetch && blood build --release --opt=3 --lto=thin -o /usr/local/bin/pizzaria-blood

EXPOSE 8001
CMD ["/usr/local/bin/pizzaria-blood"]
