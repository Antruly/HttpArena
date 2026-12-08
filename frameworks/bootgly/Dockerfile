# The official Bootgly kit image: PHP 8.4 + the framework + its Console and Web platforms
ARG BOOTGLY_KIT=bootgly/bootgly.kit:1.4.4
FROM ${BOOTGLY_KIT}

# The project registry and the HttpArena project, baked into the kit's projects/
COPY projects/ /bootgly/projects/

# The server, in the foreground
CMD ["project", "HttpArena", "start", "-f"]
