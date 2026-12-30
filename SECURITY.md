# Security

## Supported scope

Version 0.1.0 is a developer preview, not a production network service. No stable supported version or security response SLA is established.

The library is a trusted in-process component. Applications must authenticate users and hosts, authorize administrative operations, enforce external resource limits and provide canonical identifiers. Match references are lookup keys; host capabilities are not remote credentials. Custom rating functions must be trusted, bounded and deterministic.

All state is in memory. History and unread events are kept within limits the host sets, and at most 1,024 groups can be queued or in matches. Penalty records and places awaiting clearance have no limit of their own. Restart loses state, ratings and retry history. A missing teardown acknowledgment intentionally retains the host claim. The library does not implement remote authentication, durable recovery, physical arena isolation or a hostile-code sandbox.

## Reporting a vulnerability

Do not disclose exploit details, secrets or private player data in public issues. Use the repository's private vulnerability reporting feature (Security tab, "Report a vulnerability"). If it is unavailable, write to support@subspacereclamation.com and ask for a private channel, without the details of the vulnerability.

Provide the affected version or revision, a minimal synthetic reproduction, expected and observed behavior, and potential impact. Never include real credentials or personal information. Coordinate disclosure with maintainers before releasing exploit details.
