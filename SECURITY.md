# Security Policy

## Reporting a vulnerability

Do not open a public issue for security problems. Use GitHub's private
vulnerability reporting for this repository:

https://github.com/akw3s/OpenSource-Studio/security/advisories/new

Include the affected component, reproduction steps, and impact. Please remove
passwords, private keys, tokens, and personal file contents from logs or
screenshots before sending a report.

## Scope

Security-sensitive areas include the SSH/SFTP client, secret storage, plugin
sandboxing (post-1.0), file-provider path validation, and update verification.
The project does not operate a server or cloud sync service.
