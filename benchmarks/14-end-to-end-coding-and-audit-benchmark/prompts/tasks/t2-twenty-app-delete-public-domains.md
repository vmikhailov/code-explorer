# Task 2 (twenty): Deleting an Application Orphans Its Public Domains

Implement the fix in `<REPO_DIR>` (`packages/twenty-server`).

## Problem Description
Custom applications installed in a workspace can own registered public domains (`publicDomain` rows linked by `applicationId` and `workspaceId`).

Currently, when a workspace application is deleted (by `universalIdentifier` and `workspaceId`) in `twenty-server`, public domains owned by that application and their external DNS hostnames are left orphaned.

## Required Behavior
Update the workspace application deletion flow (taking `universalIdentifier` and `workspaceId`) so that:
1. If no application with `universalIdentifier` exists in `workspaceId`, throw the existing `APPLICATION_NOT_FOUND` exception without deleting any public domains or triggering external DNS cleanup.
2. When deleting an existing application in `workspaceId`, remove all public domains owned by that application in `workspaceId` cleanly (including external DNS cleanup and any related workspace state), while leaving public domains belonging to other applications or other workspaces untouched.
