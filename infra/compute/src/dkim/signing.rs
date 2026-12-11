//! Finalizes outbound Messages for SMTP Submission, JMAP and Test Send.

use haku_auth::dkim::{
    KeyBinding, SealedPrivateKey, SelectorName, open_private_key, signature_header,
};
use haku_core::submission::{PREPARED_MESSAGE_OVERHEAD, SubmissionRejection};
use haku_protocol::submission::PreparedMessage;
use haku_storage::{ActiveSelector, DkimMode, InstanceId};

use crate::Compute;

/// The connection kind used to decide whether Compute must sign.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnectionKind {
    ExternalSmtp,
    HakuRelay,
}

/// The exact bytes and delivery metadata stored for an outbound Message.
pub(crate) struct PreparedOutbound {
    pub(crate) bytes: Vec<u8>,
    pub(crate) has_8bit_body: bool,
    pub(crate) haku_dkim_signed: bool,
}

impl Compute {
    /// Finalizes the exact outbound copy, including the Domain's signature when
    /// required. Callers must store and deliver these bytes without further modification.
    pub(crate) async fn prepare_outbound_message(
        &self,
        instance_id: InstanceId,
        domain: &str,
        source_len: usize,
        mut prepared: PreparedMessage,
        connection: ConnectionKind,
    ) -> Result<PreparedOutbound, SubmissionRejection> {
        let source_size =
            u64::try_from(source_len).map_err(|_overflow| SubmissionRejection::TooLarge)?;
        if source_size > self.max_message_size {
            return Err(SubmissionRejection::TooLarge);
        }
        let (mode, selector) = self
            .databases
            .dkim_signing_state(instance_id, domain)
            .await
            .map_err(|_cause| signing_unavailable("read_signing_state"))?;
        let haku_dkim_signed =
            mode == DkimMode::HakuManaged || connection == ConnectionKind::HakuRelay;
        if haku_dkim_signed {
            let selector = selector.ok_or(SubmissionRejection::DkimNoActiveSelector)?;
            prepared.bytes = self
                .sign_message(instance_id, domain, selector, prepared.bytes)
                .await?;
        }
        let prepared_size = u64::try_from(prepared.bytes.len())
            .map_err(|_overflow| SubmissionRejection::TooLarge)?;
        if prepared_size > source_size.saturating_add(PREPARED_MESSAGE_OVERHEAD) {
            return Err(SubmissionRejection::TooLarge);
        }
        Ok(PreparedOutbound {
            bytes: prepared.bytes,
            has_8bit_body: prepared.has_8bit_body,
            haku_dkim_signed,
        })
    }

    async fn sign_message(
        &self,
        instance_id: InstanceId,
        domain: &str,
        selector: ActiveSelector,
        mut bytes: Vec<u8>,
    ) -> Result<Vec<u8>, SubmissionRejection> {
        let kek = self
            .dkim
            .key_encryption_key
            .as_ref()
            .ok_or(SubmissionRejection::DkimKekMissing)?;
        if kek.id() != selector.kek_id {
            return Err(SubmissionRejection::DkimKekMismatch);
        }
        let selector_name = SelectorName::new(&selector.name)
            .map_err(|_cause| signing_unavailable("read_selector_name"))?;
        let sealed = SealedPrivateKey {
            nonce: selector
                .nonce
                .try_into()
                .map_err(|_cause| signing_unavailable("read_key_nonce"))?,
            ciphertext: selector.ciphertext,
        };
        let binding = KeyBinding {
            instance_id: &instance_id.to_string(),
            domain,
            selector: selector_name.as_str(),
        };
        let key = open_private_key(kek, binding, &sealed)
            .map_err(|_cause| signing_unavailable("open_private_key"))?;
        let domain = domain.to_owned();
        tokio::task::spawn_blocking(move || {
            let header = signature_header(&domain, &selector_name, &key, &bytes)
                .map_err(|_cause| signing_unavailable("sign_message"))?;
            drop(bytes.splice(..0, header.into_bytes()));
            Ok(bytes)
        })
        .await
        .map_err(|_cause| signing_unavailable("signing_task"))?
    }
}

fn signing_unavailable(stage: &'static str) -> SubmissionRejection {
    tracing::warn!(
        event = "dkim.signing_failed",
        stage,
        "DKIM signing unavailable"
    );
    SubmissionRejection::DkimUnavailable
}
