use super::{Actor, Error, Result, now};
use boblm_store::HandoffFlow;

impl Actor {
    pub(super) async fn cross_handoff_flow(&mut self) -> Result<HandoffFlow> {
        let id = self.id.clone();
        let mut flow = self
            .db(move |store| store.reader()?.handoff_flow(&id))
            .await?;
        if matches!(flow, HandoffFlow::Moved) {
            if self.driver.is_some() {
                // The cutover transaction already settled the durable input. No source
                // shutdown path may transition messages that now belong to the replacement.
                self.pending.clear();
                self.finish_stop(true).await?;
                self.disconnect().await?;
            }
            return Ok(flow);
        }
        if self.stopped || self.bootstrap_turn {
            return Ok(flow);
        }
        let id = self.id.clone();
        let changed = if matches!(
            flow,
            HandoffFlow::Requested {
                turn_ended: true,
                ..
            }
        ) {
            self.db(move |store| store.advance_cross_handoff(&id, now()))
                .await?;
            true
        } else if matches!(&flow, HandoffFlow::Requested { instruction, .. }
            if self.disconnect_hold || self.messages.values().any(|message|
                message.uuid == *instruction && message.delivery_state == "rejected"))
        {
            self.db(move |store| store.fail_cross_handoff(&id, now()))
                .await?;
            true
        } else if matches!(flow, HandoffFlow::Normal)
            && self.check_cross_handoff
            && (self.active
                || self.compacting
                || !self.pending.is_empty()
                || self
                    .messages
                    .values()
                    .any(|m| matches!(m.delivery_state.as_str(), "queued" | "uncertain"))
                || self
                    .jobs
                    .as_ref()
                    .is_some_and(|jobs| !jobs.tasks.is_empty()))
        {
            self.check_cross_handoff = false;
            let session = self.session().await?;
            match self
                .factory
                .cross_handoff_destination(&self.store, &session, self.active)
                .await
            {
                Ok(Some(route)) => {
                    self.db(move |store| store.request_cross_handoff(&id, &route, now()))
                        .await?
                }
                Ok(None) => false,
                Err(error) => {
                    eprintln!(
                        "BobLM could not check handoff availability for {id}: {error}. It will check again on the next usage poll."
                    );
                    false
                }
            }
        } else {
            false
        };
        if changed {
            self.release_hold();
            self.refresh().await?;
            let id = self.id.clone();
            flow = self
                .db(move |store| store.reader()?.handoff_flow(&id))
                .await?;
        }
        Ok(flow)
    }

    pub(super) async fn recover_handoff_control(&mut self) -> Result<()> {
        let id = self.id.clone();
        if self
            .db(move |store| {
                let flow = store.reader()?.handoff_flow(&id)?;
                if matches!(
                    flow,
                    HandoffFlow::Requested { .. } | HandoffFlow::Bootstrap(_)
                ) {
                    store.recover_cross_handoff(&id, now())
                } else {
                    Ok(false)
                }
            })
            .await?
        {
            self.release_hold();
            self.refresh().await?;
        }
        Ok(())
    }

    pub(super) async fn finish_handoff(
        &mut self,
        summary: String,
        transcript: Option<String>,
    ) -> Result<String> {
        let id = self.id.clone();
        if let Some(target) = self
            .db(move |store| store.reader()?.handoff_successor(&id))
            .await?
        {
            return Ok(target);
        }
        if self.stopped {
            return Err(Error::Invalid(
                "The owner stopped this chat. Resume it before completing the handoff.".into(),
            ));
        }
        if summary.trim().is_empty() || summary.len() > boblm_tuning::MAX_MESSAGE_BYTES / 2 {
            return Err(Error::Invalid("The handoff needs a nonempty summary no larger than half the message size limit. Edit the summary and call hand_off again.".into()));
        }
        let id = self.id.clone();
        let requested = self
            .db(move |store| store.reader()?.requested_handoff_destination(&id))
            .await?
            .ok_or_else(|| {
                Error::Invalid(
                    "This chat has no requested handoff. Continue on its current plan.".into(),
                )
            })?;
        self.consume_ready_events().await?;
        if self.driver.is_none()
            || !self
                .jobs
                .as_ref()
                .is_some_and(|jobs| jobs.available && jobs.tasks.is_empty())
        {
            return Err(Error::Invalid("BobLM cannot hand off this chat until it confirms that all background jobs have finished. Wait for the jobs to finish, then call hand_off again.".into()));
        }
        let session = self.session().await?;
        let route = self
            .factory
            .cross_handoff_destination(&self.store, &session, true)
            .await?;
        if route.as_ref() != Some(&requested) {
            return Err(Error::Invalid("The handoff destination is no longer available. End this turn so BobLM can settle the request.".into()));
        }
        // Drain acknowledgments that arrived while reading allowance, before committing the cutover.
        self.consume_ready_events().await?;
        if self.driver.is_none()
            || !self
                .jobs
                .as_ref()
                .is_some_and(|jobs| jobs.available && jobs.tasks.is_empty())
        {
            return Err(Error::Invalid("The job inventory changed during handoff. Wait for BobLM to confirm there are no background jobs, then call hand_off again.".into()));
        }
        let id = self.id.clone();
        let replacement = self
            .db(move |store| {
                store.finish_cross_handoff(&id, &summary, transcript.as_deref(), now())
            })
            .await?;
        self.pending.clear();
        Ok(replacement)
    }
}
