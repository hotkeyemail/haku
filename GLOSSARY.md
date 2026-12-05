# Haku

Haku is an email infrastructure platform: organizations create isolated email environments and manage domains, mail accounts and mail inside them.

## Platform

**Organization**:
The top-level owner of **Instances**, to which **Users** belong.
_Avoid_: Team, workspace, tenant

**User**:
A person who signs in to the console, API or CLI on behalf of an **Organization**.
_Avoid_: Member, account

**Instance**:
An independent email environment owned by an **Organization**, with its own **Domains**, **Mail Accounts**, settings and isolated data.
_Avoid_: Server, tenant, environment

## Mail

**Domain**:
An internet domain connected to and verified for one **Instance**, under which **Mail Accounts** have addresses.

**Mail Account**:
An email address with credentials that a mail client or application uses to send and receive over IMAP and SMTP, belonging to one **Instance**.
_Avoid_: Account, user, mailbox

**Message**:
A single email held by a **Mail Account**, which keeps one identity while it is in one or more **Mailboxes**.

**Thread**:
The **Messages** of one **Mail Account** that belong to the same conversation.
_Avoid_: Conversation

**Mailbox**:
A named collection of **Messages** inside a **Mail Account**, such as INBOX or Sent.
_Avoid_: Folder, inbox (except for INBOX itself)
