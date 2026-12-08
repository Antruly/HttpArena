FROM dart:3.14 AS build
WORKDIR /app
COPY pubspec.yaml ./
RUN dart pub get
COPY build.yaml ./
COPY bin bin
COPY lib lib
RUN dart run build_runner build
RUN dart build cli --target bin/server.dart --output /app/build

# The dart image's /runtime holds the few libs an AOT binary needs.
FROM scratch
COPY --from=build /runtime/ /
COPY --from=build /app/build/bundle /app
COPY resources /app/resources
EXPOSE 8080 8081 8082 8443
WORKDIR /app
ENTRYPOINT ["/app/bin/server"]
